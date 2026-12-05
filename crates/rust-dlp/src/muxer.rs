use std::io::{Read, Seek, SeekFrom, Write};

use mp4::{
    AacConfig, AvcConfig, FourCC, MediaType, Mp4Config, Mp4Reader, Mp4Sample, Mp4Writer,
    TrackConfig, TrackType,
};

use crate::{Error, Result};

pub fn mux_mp4<VR, AR, W>(video_input: &mut VR, audio_input: &mut AR, output: &mut W) -> Result<u64>
where
    VR: Read + Seek,
    AR: Read + Seek,
    W: Write + Seek,
{
    let video_size = input_size(video_input)?;
    let audio_size = input_size(audio_input)?;
    let video_fragments = fragment_locations(video_input, video_size)?;
    let audio_fragments = fragment_locations(audio_input, audio_size)?;
    let mut video = Mp4Reader::read_header(&mut *video_input, video_size)?;
    let mut audio = Mp4Reader::read_header(&mut *audio_input, audio_size)?;
    let (video_id, video_config) = track_config(&video, TrackType::Video)?;
    let (audio_id, audio_config) = track_config(&audio, TrackType::Audio)?;
    let video_samples = video.sample_count(video_id)?;
    let audio_samples = audio.sample_count(audio_id)?;
    if video_samples == 0 || audio_samples == 0 {
        return Err(Error::Mp4MuxUnsupported(
            "both source tracks must contain samples".to_owned(),
        ));
    }
    if video.is_fragmented() != audio.is_fragmented() {
        return Err(Error::Mp4MuxUnsupported(
            "fragmented and non-fragmented MP4 tracks cannot be mixed".to_owned(),
        ));
    }

    let config = Mp4Config {
        major_brand: FourCC::from(*b"isom"),
        minor_version: 512,
        compatible_brands: vec![
            FourCC::from(*b"isom"),
            FourCC::from(*b"iso2"),
            FourCC::from(*b"avc1"),
            FourCC::from(*b"mp41"),
        ],
        timescale: 1_000_000,
    };
    let mut muxer = Mp4Writer::write_start(output, &config)?;
    muxer.add_track(&video_config)?;
    muxer.add_track(&audio_config)?;

    if video.is_fragmented() {
        let video_samples = fragment_samples(&video, video_id, &video_fragments, video_size)?;
        let audio_samples = fragment_samples(&audio, audio_id, &audio_fragments, audio_size)?;
        drop(video);
        drop(audio);
        write_fragment_samples(video_input, &video_samples, &mut muxer, 1)?;
        write_fragment_samples(audio_input, &audio_samples, &mut muxer, 2)?;
    } else {
        for sample_id in 1..=video_samples {
            let sample = video
                .read_sample(video_id, sample_id)?
                .ok_or_else(|| Error::Mp4MuxUnsupported("video sample is missing".to_owned()))?;
            muxer.write_sample(1, &sample)?;
        }
        for sample_id in 1..=audio_samples {
            let sample = audio
                .read_sample(audio_id, sample_id)?
                .ok_or_else(|| Error::Mp4MuxUnsupported("audio sample is missing".to_owned()))?;
            muxer.write_sample(2, &sample)?;
        }
    }

    muxer.write_end()?;
    Ok(muxer.into_writer().seek(SeekFrom::End(0))?)
}

#[derive(Clone, Copy)]
struct FragmentLocation {
    moof_offset: u64,
    mdat_payload_offset: u64,
    mdat_end: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FragmentSample {
    offset: u64,
    size: u32,
    duration: u32,
    rendering_offset: i32,
    is_sync: bool,
}

#[derive(Clone, Copy, Default)]
struct FragmentDefaults {
    duration: u32,
    size: u32,
    flags: u32,
}

struct FragmentRun<'a> {
    base_data_offset: Option<u64>,
    data_offset: Option<i32>,
    default_sample_duration: Option<u32>,
    default_sample_size: Option<u32>,
    default_sample_flags: Option<u32>,
    first_sample_flags: Option<u32>,
    sample_count: u32,
    sample_durations: &'a [u32],
    sample_sizes: &'a [u32],
    sample_flags: &'a [u32],
    sample_cts: &'a [u32],
}

fn fragment_locations<R: Read + Seek>(
    input: &mut R,
    file_size: u64,
) -> Result<Vec<FragmentLocation>> {
    let original_position = input.stream_position()?;
    input.seek(SeekFrom::Start(0))?;
    let result = (|| {
        let mut locations = Vec::new();
        let mut pending_moof = None;
        let mut position = 0_u64;
        while position < file_size {
            input.seek(SeekFrom::Start(position))?;
            let mut header = [0_u8; 8];
            input.read_exact(&mut header)?;
            let size32 = u32::from_be_bytes(header[..4].try_into().unwrap());
            let box_type = &header[4..8];
            let (box_size, header_size) = match size32 {
                0 => (file_size - position, 8_u64),
                1 => {
                    let mut extended_size = [0_u8; 8];
                    input.read_exact(&mut extended_size)?;
                    (u64::from_be_bytes(extended_size), 16_u64)
                }
                size => (u64::from(size), 8_u64),
            };
            if box_size < header_size {
                return Err(Error::Mp4MuxUnsupported(
                    "invalid top-level MP4 box size".to_owned(),
                ));
            }
            let end = position
                .checked_add(box_size)
                .filter(|end| *end <= file_size)
                .ok_or_else(|| {
                    Error::Mp4MuxUnsupported("MP4 box extends beyond the source file".to_owned())
                })?;

            if box_type == b"moof" {
                if pending_moof.replace(position).is_some() {
                    return Err(Error::Mp4MuxUnsupported(
                        "fragmented MP4 has a movie fragment without a media-data box".to_owned(),
                    ));
                }
            } else if box_type == b"mdat"
                && let Some(moof_offset) = pending_moof.take()
            {
                locations.push(FragmentLocation {
                    moof_offset,
                    mdat_payload_offset: position + header_size,
                    mdat_end: end,
                });
            }

            position = end;
        }
        if pending_moof.is_some() {
            return Err(Error::Mp4MuxUnsupported(
                "fragmented MP4 has a movie fragment without a media-data box".to_owned(),
            ));
        }
        Ok(locations)
    })();
    input.seek(SeekFrom::Start(original_position))?;
    result
}

fn fragment_samples<R: Read + Seek>(
    reader: &Mp4Reader<R>,
    track_id: u32,
    locations: &[FragmentLocation],
    file_size: u64,
) -> Result<Vec<FragmentSample>> {
    let track = reader
        .tracks()
        .get(&track_id)
        .ok_or_else(|| Error::Mp4MuxUnsupported("source track is missing".to_owned()))?;
    let trex = reader
        .moov
        .mvex
        .as_ref()
        .map(|mvex| &mvex.trex)
        .filter(|trex| trex.track_id == track_id);
    let default_duration = trex
        .map(|trex| trex.default_sample_duration)
        .unwrap_or(track.default_sample_duration);
    let runs = reader
        .moofs
        .iter()
        .map(|moof| {
            moof.trafs
                .iter()
                .filter(|traf| traf.tfhd.track_id == track_id)
                .map(|traf| {
                    let trun = traf.trun.as_ref().ok_or_else(|| {
                        Error::Mp4MuxUnsupported("fragment has no track run".to_owned())
                    })?;
                    Ok(FragmentRun {
                        base_data_offset: traf.tfhd.base_data_offset,
                        data_offset: trun.data_offset,
                        default_sample_duration: traf.tfhd.default_sample_duration,
                        default_sample_size: traf.tfhd.default_sample_size,
                        default_sample_flags: traf.tfhd.default_sample_flags,
                        first_sample_flags: trun.first_sample_flags,
                        sample_count: trun.sample_count,
                        sample_durations: &trun.sample_durations,
                        sample_sizes: &trun.sample_sizes,
                        sample_flags: &trun.sample_flags,
                        sample_cts: &trun.sample_cts,
                    })
                })
                .collect::<Result<Vec<_>>>()
        })
        .collect::<Result<Vec<_>>>()?;
    fragment_sample_descriptors(
        &runs,
        locations,
        file_size,
        FragmentDefaults {
            duration: default_duration,
            size: trex.map_or(0, |trex| trex.default_sample_size),
            flags: trex.map_or(0, |trex| trex.default_sample_flags),
        },
    )
}

fn fragment_sample_descriptors(
    moofs: &[Vec<FragmentRun<'_>>],
    locations: &[FragmentLocation],
    file_size: u64,
    defaults: FragmentDefaults,
) -> Result<Vec<FragmentSample>> {
    if moofs.len() != locations.len() {
        return Err(Error::Mp4MuxUnsupported(
            "could not map fragmented MP4 movie fragments to media data".to_owned(),
        ));
    }
    let mut samples = Vec::new();

    for (moof, location) in moofs.iter().zip(locations) {
        let mut next_data_offset = None;
        for run in moof {
            let base_offset = run.base_data_offset.unwrap_or(location.moof_offset);
            let mut data_offset = if let Some(offset) = run.data_offset {
                add_signed_offset(base_offset, offset)?
            } else if let Some(next_data_offset) = next_data_offset {
                next_data_offset
            } else if run.base_data_offset.is_some() {
                base_offset
            } else {
                location.mdat_payload_offset
            };

            for sample_index in 0..run.sample_count as usize {
                let size = run
                    .sample_sizes
                    .get(sample_index)
                    .copied()
                    .or(run.default_sample_size)
                    .filter(|size| *size > 0)
                    .or_else(|| (defaults.size > 0).then_some(defaults.size))
                    .ok_or_else(|| {
                        Error::Mp4MuxUnsupported(
                            "fragment does not provide sample sizes".to_owned(),
                        )
                    })?;
                let duration = run
                    .sample_durations
                    .get(sample_index)
                    .copied()
                    .or(run.default_sample_duration)
                    .filter(|duration| *duration > 0)
                    .or_else(|| (defaults.duration > 0).then_some(defaults.duration))
                    .ok_or_else(|| {
                        Error::Mp4MuxUnsupported(
                            "fragment does not provide sample durations".to_owned(),
                        )
                    })?;
                let end = data_offset
                    .checked_add(u64::from(size))
                    .filter(|end| *end <= file_size && *end <= location.mdat_end)
                    .ok_or_else(|| {
                        Error::Mp4MuxUnsupported(
                            "fragment sample extends beyond its media-data box".to_owned(),
                        )
                    })?;
                if data_offset < location.mdat_payload_offset {
                    return Err(Error::Mp4MuxUnsupported(
                        "fragment sample starts before its media-data box".to_owned(),
                    ));
                }
                let flags = run
                    .sample_flags
                    .get(sample_index)
                    .copied()
                    .or_else(|| {
                        (sample_index == 0)
                            .then_some(run.first_sample_flags)
                            .flatten()
                    })
                    .or(run.default_sample_flags)
                    .unwrap_or(defaults.flags);
                let rendering_offset = run
                    .sample_cts
                    .get(sample_index)
                    .copied()
                    .map(|offset| offset as i32)
                    .unwrap_or(0);
                samples.push(FragmentSample {
                    offset: data_offset,
                    size,
                    duration,
                    rendering_offset,
                    is_sync: flags & 0x0001_0000 == 0,
                });
                data_offset = end;
            }
            next_data_offset = Some(data_offset);
        }
    }
    if samples.is_empty() {
        return Err(Error::Mp4MuxUnsupported(
            "fragmented track contains no samples".to_owned(),
        ));
    }
    Ok(samples)
}

fn add_signed_offset(base: u64, offset: i32) -> Result<u64> {
    if offset >= 0 {
        base.checked_add(offset as u64)
    } else {
        base.checked_sub(u64::from(offset.unsigned_abs()))
    }
    .ok_or_else(|| Error::Mp4MuxUnsupported("invalid fragment data offset".to_owned()))
}

fn write_fragment_samples<R: Read + Seek, W: Write + Seek>(
    input: &mut R,
    samples: &[FragmentSample],
    muxer: &mut Mp4Writer<W>,
    output_track_id: u32,
) -> Result<()> {
    for sample in samples {
        input.seek(SeekFrom::Start(sample.offset))?;
        let mut bytes = vec![0_u8; sample.size as usize];
        input.read_exact(&mut bytes)?;
        muxer.write_sample(
            output_track_id,
            &Mp4Sample {
                start_time: 0,
                duration: sample.duration,
                rendering_offset: sample.rendering_offset,
                is_sync: sample.is_sync,
                bytes: bytes.into(),
            },
        )?;
    }
    Ok(())
}

fn input_size<R: Seek>(input: &mut R) -> Result<u64> {
    let position = input.stream_position()?;
    let size = input.seek(SeekFrom::End(0))?;
    input.seek(SeekFrom::Start(position))?;
    Ok(size)
}

fn track_config<R: Read + Seek>(
    reader: &Mp4Reader<R>,
    track_type: TrackType,
) -> Result<(u32, TrackConfig)> {
    let track = reader
        .tracks()
        .iter()
        .find(|(_, track)| track.track_type().ok() == Some(track_type))
        .map(|(&track_id, track)| (track_id, track))
        .ok_or_else(|| Error::Mp4MuxUnsupported(format!("no {track_type} track was found")))?;
    let (track_id, track) = track;
    let mut config = match (track_type, track.media_type()?) {
        (TrackType::Video, MediaType::H264) => TrackConfig::from(AvcConfig {
            width: track.width(),
            height: track.height(),
            seq_param_set: track.sequence_parameter_set()?.to_vec(),
            pic_param_set: track.picture_parameter_set()?.to_vec(),
        }),
        (TrackType::Audio, MediaType::AAC) => TrackConfig::from(AacConfig {
            bitrate: track.bitrate(),
            profile: track.audio_profile()?,
            freq_index: track.sample_freq_index()?,
            chan_conf: track.channel_config()?,
        }),
        (_, media_type) => {
            return Err(Error::Mp4MuxUnsupported(format!(
                "{track_type} codec {media_type} is not supported (currently supports H.264 and AAC)"
            )));
        }
    };
    config.timescale = track.timescale();
    config.language = track.language().to_owned();
    Ok((track_id, config))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use mp4::{
        AacConfig, AvcConfig, Bytes, FourCC, Mp4Config, Mp4Reader, Mp4Sample, Mp4Writer,
        TrackConfig,
    };

    use super::*;

    fn source_mp4(config: TrackConfig, sample: Mp4Sample) -> Cursor<Vec<u8>> {
        let mp4_config = Mp4Config {
            major_brand: FourCC::from(*b"isom"),
            minor_version: 512,
            compatible_brands: vec![FourCC::from(*b"isom")],
            timescale: 1000,
        };
        let mut writer = Mp4Writer::write_start(Cursor::new(Vec::new()), &mp4_config).unwrap();
        writer.add_track(&config).unwrap();
        writer.write_sample(1, &sample).unwrap();
        writer.write_end().unwrap();
        Cursor::new(writer.into_writer().into_inner())
    }

    #[test]
    fn maps_fragment_sample_offsets_and_timing() {
        let durations = [1500, 1500];
        let sizes = [2, 3];
        let flags = [0, 0x0001_0000];
        let moofs = [vec![FragmentRun {
            base_data_offset: None,
            data_offset: Some(100),
            default_sample_duration: None,
            default_sample_size: None,
            default_sample_flags: None,
            first_sample_flags: None,
            sample_count: 2,
            sample_durations: &durations,
            sample_sizes: &sizes,
            sample_flags: &flags,
            sample_cts: &[],
        }]];
        let locations = [FragmentLocation {
            moof_offset: 100,
            mdat_payload_offset: 200,
            mdat_end: 205,
        }];

        let samples =
            fragment_sample_descriptors(&moofs, &locations, 205, FragmentDefaults::default())
                .unwrap();

        assert_eq!(
            samples,
            [
                FragmentSample {
                    offset: 200,
                    size: 2,
                    duration: 1500,
                    rendering_offset: 0,
                    is_sync: true,
                },
                FragmentSample {
                    offset: 202,
                    size: 3,
                    duration: 1500,
                    rendering_offset: 0,
                    is_sync: false,
                },
            ]
        );
    }

    #[test]
    fn finds_mdat_offsets_for_fragmented_mp4() {
        let moof = mp4_box(*b"moof", &[]);
        let mdat = mp4_box(*b"mdat", b"sample bytes");
        let mut bytes = moof.clone();
        bytes.extend_from_slice(&mdat);
        let mut input = Cursor::new(bytes);
        let file_size = input_size(&mut input).unwrap();

        let locations = fragment_locations(&mut input, file_size).unwrap();

        assert_eq!(locations.len(), 1);
        assert_eq!(locations[0].moof_offset, 0);
        assert_eq!(locations[0].mdat_payload_offset, moof.len() as u64 + 8);
        assert_eq!(locations[0].mdat_end, (moof.len() + mdat.len()) as u64);
    }

    fn mp4_box(box_type: [u8; 4], payload: &[u8]) -> Vec<u8> {
        let size = u32::try_from(payload.len() + 8).unwrap();
        let mut bytes = size.to_be_bytes().to_vec();
        bytes.extend_from_slice(&box_type);
        bytes.extend_from_slice(payload);
        bytes
    }

    #[test]
    fn muxes_h264_video_and_aac_audio_into_one_mp4() {
        let video = source_mp4(
            AvcConfig {
                width: 16,
                height: 16,
                seq_param_set: vec![0x67, 0x42, 0x00, 0x1e, 0x95],
                pic_param_set: vec![0x68, 0xce, 0x06, 0xe2],
            }
            .into(),
            Mp4Sample {
                start_time: 0,
                duration: 1000,
                rendering_offset: 0,
                is_sync: true,
                bytes: Bytes::from_static(&[0x01, 0x02, 0x03]),
            },
        );
        let audio = source_mp4(
            AacConfig::default().into(),
            Mp4Sample {
                start_time: 0,
                duration: 1024,
                rendering_offset: 0,
                is_sync: true,
                bytes: Bytes::from_static(&[0x04, 0x05]),
            },
        );
        let mut video = video;
        let mut audio = audio;
        let mut output = Cursor::new(Vec::new());

        let output_size = mux_mp4(&mut video, &mut audio, &mut output).unwrap();

        assert_eq!(output_size, output.get_ref().len() as u64);
        output.set_position(0);
        let merged = Mp4Reader::read_header(&mut output, output_size).unwrap();
        assert_eq!(merged.tracks().len(), 2);
        assert_eq!(
            merged
                .tracks()
                .values()
                .filter(|track| track.track_type().unwrap() == TrackType::Video)
                .count(),
            1
        );
        assert_eq!(
            merged
                .tracks()
                .values()
                .filter(|track| track.track_type().unwrap() == TrackType::Audio)
                .count(),
            1
        );
        assert_eq!(
            merged
                .tracks()
                .keys()
                .map(|track_id| merged.sample_count(*track_id).unwrap())
                .collect::<Vec<_>>(),
            [1, 1]
        );
        assert_eq!(merged.duration(), std::time::Duration::from_millis(1024));
    }
}
