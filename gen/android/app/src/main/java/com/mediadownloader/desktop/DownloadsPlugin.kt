package com.mediadownloader.desktop

import android.Manifest
import android.app.Activity
import android.content.ContentValues
import android.content.pm.PackageManager
import android.media.MediaScannerConnection
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import android.util.Log
import android.webkit.MimeTypeMap
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.Permission
import app.tauri.annotation.PermissionCallback
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File
import java.io.IOException

@InvokeArg
class SaveToDownloadsArgs {
  lateinit var sourcePath: String
}

@TauriPlugin(
  permissions = [
    Permission(
      strings = [Manifest.permission.WRITE_EXTERNAL_STORAGE],
      alias = "legacy-storage"
    )
  ]
)
class DownloadsPlugin(private val activity: Activity) : Plugin(activity) {
  @Command
  fun saveToDownloads(invoke: Invoke) {
    if (
      Build.VERSION.SDK_INT < Build.VERSION_CODES.Q &&
      activity.checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE) !=
        PackageManager.PERMISSION_GRANTED
    ) {
      requestPermissionForAlias("legacy-storage", invoke, "saveAfterPermission")
      return
    }

    saveInBackground(invoke)
  }

  @PermissionCallback
  fun saveAfterPermission(invoke: Invoke) {
    if (
      activity.checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE) !=
        PackageManager.PERMISSION_GRANTED
    ) {
      invoke.reject("Storage permission was not granted.")
      return
    }

    saveInBackground(invoke)
  }

  private fun saveInBackground(invoke: Invoke) {
    val args = invoke.parseArgs(SaveToDownloadsArgs::class.java)
    Thread {
      try {
        val result = publishFile(args.sourcePath)
        invoke.resolve(result)
      } catch (error: Exception) {
        invoke.reject(error.message ?: "Could not save the download to Downloads.")
      }
    }.start()
  }

  private fun publishFile(sourcePath: String): JSObject {
    val source = File(sourcePath).canonicalFile
    val privateDownloadDir =
      File(activity.applicationInfo.dataDir, "Media Downloader").canonicalFile
    if (
      !source.isFile ||
      !source.path.startsWith(privateDownloadDir.path + File.separator)
    ) {
      throw IOException("The downloaded file is not in the app's temporary download folder.")
    }

    val relativePath = "${Environment.DIRECTORY_DOWNLOADS}/Media Downloader"
    val extension = source.extension.lowercase()
    val mimeType =
      MimeTypeMap.getSingleton().getMimeTypeFromExtension(extension)
        ?: "application/octet-stream"

    val result =
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
        publishWithMediaStore(source, relativePath, mimeType)
      } else {
        publishWithLegacyStorage(source, mimeType)
      }

    if (!source.delete()) {
      Log.w(TAG, "Published ${source.name}, but could not remove its private temporary copy.")
    }
    return result
  }

  private fun publishWithMediaStore(
    source: File,
    relativePath: String,
    mimeType: String
  ): JSObject {
    val resolver = activity.contentResolver
    val collection = MediaStore.Downloads.EXTERNAL_CONTENT_URI
    val displayName = uniqueMediaStoreName(collection, source.name, relativePath)
    val values =
      ContentValues().apply {
        put(MediaStore.MediaColumns.DISPLAY_NAME, displayName)
        put(MediaStore.MediaColumns.MIME_TYPE, mimeType)
        put(MediaStore.MediaColumns.RELATIVE_PATH, relativePath)
        put(MediaStore.MediaColumns.IS_PENDING, 1)
      }
    val uri =
      resolver.insert(collection, values)
        ?: throw IOException("Android could not create the file in Downloads.")

    try {
      val output =
        resolver.openOutputStream(uri, "w")
          ?: throw IOException("Android could not open the new file in Downloads.")
      source.inputStream().use { input -> output.use { input.copyTo(it) } }

      val ready = ContentValues().apply { put(MediaStore.MediaColumns.IS_PENDING, 0) }
      if (resolver.update(uri, ready, null, null) != 1) {
        throw IOException("Android could not finish publishing the file in Downloads.")
      }
    } catch (error: Exception) {
      resolver.delete(uri, null, null)
      throw error
    }

    return downloadResult(relativePath, displayName, uri.toString())
  }

  private fun uniqueMediaStoreName(
    collection: Uri,
    originalName: String,
    relativePath: String
  ): String {
    val nameWithoutExtension = originalName.substringBeforeLast('.', originalName)
    val extension = originalName.substringAfterLast('.', "")
    var candidate = originalName
    var suffix = 1
    while (
      activity.contentResolver.query(
        collection,
        arrayOf(MediaStore.MediaColumns._ID),
        "${MediaStore.MediaColumns.DISPLAY_NAME} = ? AND ${MediaStore.MediaColumns.RELATIVE_PATH} = ?",
        arrayOf(candidate, relativePath),
        null
      )?.use { it.moveToFirst() } == true
    ) {
      candidate =
        if (extension.isEmpty()) {
          "$nameWithoutExtension ($suffix)"
        } else {
          "$nameWithoutExtension ($suffix).$extension"
        }
      suffix++
    }
    return candidate
  }

  @Suppress("DEPRECATION")
  private fun publishWithLegacyStorage(source: File, mimeType: String): JSObject {
    val directory =
      File(
        Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS),
        "Media Downloader"
      )
    if (!directory.exists() && !directory.mkdirs()) {
      throw IOException("Could not create the Downloads/Media Downloader folder.")
    }

    val destination = uniqueLegacyFile(directory, source.name)
    try {
      source.inputStream().use { input -> destination.outputStream().use { input.copyTo(it) } }
    } catch (error: Exception) {
      destination.delete()
      throw error
    }
    MediaScannerConnection.scanFile(
      activity,
      arrayOf(destination.absolutePath),
      arrayOf(mimeType),
      null
    )

    return downloadResult("Download/Media Downloader", destination.name, destination.absolutePath)
  }

  private fun uniqueLegacyFile(directory: File, originalName: String): File {
    val nameWithoutExtension = originalName.substringBeforeLast('.', originalName)
    val extension = originalName.substringAfterLast('.', "")
    var candidate = File(directory, originalName)
    var suffix = 1
    while (candidate.exists()) {
      val name =
        if (extension.isEmpty()) {
          "$nameWithoutExtension ($suffix)"
        } else {
          "$nameWithoutExtension ($suffix).$extension"
        }
      candidate = File(directory, name)
      suffix++
    }
    return candidate
  }

  private fun downloadResult(folderPath: String, displayName: String, filePath: String): JSObject {
    return JSObject().apply {
      put("folderPath", folderPath)
      put("filePath", filePath)
      put("displayName", displayName)
    }
  }

  private companion object {
    const val TAG = "MediaDownloader"
  }
}
