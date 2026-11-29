package com.clarora.app

import android.app.Activity
import android.content.Intent
import android.database.Cursor
import android.net.Uri
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.system.ErrnoException
import android.system.Os
import android.system.OsConstants
import com.facebook.react.bridge.ActivityEventListener
import com.facebook.react.bridge.Arguments
import com.facebook.react.bridge.Promise
import com.facebook.react.bridge.ReactApplicationContext
import com.facebook.react.bridge.ReactContextBaseJavaModule
import com.facebook.react.bridge.ReactMethod
import com.facebook.react.bridge.ReadableMap
import java.io.File
import java.io.FileOutputStream
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import java.util.concurrent.ConcurrentHashMap

class ClaroraFilePickerModule(private val context: ReactApplicationContext) :
  ReactContextBaseJavaModule(context), ActivityEventListener {

  private var pendingPick: Promise? = null
  private var pendingCapture: Promise? = null
  private var pendingCapturePath: String? = null

  init {
    context.addActivityEventListener(this)
  }

  override fun getName(): String = "RNAndroidFilePicker"

  private class MediaHashTask {
    @Volatile var cancelled = false
    @Volatile var connection: HttpURLConnection? = null
  }

  private val releaseExtensions = setOf(
    "mp3", "m4a", "m4b", "wav", "aac", "flac", "ogg", "opus", "aif", "aiff", "caf", "wma", "amr", "mp4", "webm", "mka"
  )
  private val releaseAttachmentName = Regex("media_[0-9]+")
  private val mediaHashes = ConcurrentHashMap<String, MediaHashTask>()

  @ReactMethod
  fun cancelRemoteMediaHash(token: String) {
    mediaHashes[token]?.let {
      it.cancelled = true
      it.connection?.disconnect()
    }
  }

  @ReactMethod
  fun hashRemoteMedia(token: String, url: String, headers: ReadableMap, size: Double, promise: Promise) {
    val task = MediaHashTask()
    mediaHashes[token] = task
    Thread {
      try {
        val target = URL(url)
        require(target.protocol == "https" && size > 0)
        val connection = (target.openConnection() as HttpURLConnection).apply {
          connectTimeout = 15000
          readTimeout = 20000
          instanceFollowRedirects = false
          setRequestProperty("Accept-Encoding", "identity")
          for ((name, value) in headers.toHashMap()) setRequestProperty(name, value as String)
        }
        task.connection = connection
        check(!task.cancelled)
        check(connection.responseCode == 200)
        val expected = size.toLong()
        val declared = connection.getHeaderField("Content-Length")?.toLongOrNull()
        if (declared != null && declared != expected) {
          promise.resolve(null)
          return@Thread
        }
        val digest = MessageDigest.getInstance("SHA-256")
        var received = 0L
        connection.inputStream.use { input ->
          val buffer = ByteArray(65536)
          while (true) {
            check(!task.cancelled)
            val count = input.read(buffer)
            if (count < 0) break
            received += count
            if (received > expected) {
              promise.resolve(null)
              return@Thread
            }
            digest.update(buffer, 0, count)
          }
        }
        check(!task.cancelled)
        promise.resolve(if (received == expected) digest.digest().joinToString("") { "%02x".format(it) } else null)
      } catch (error: Exception) {
        promise.reject("media_hash_failed", "Could not verify the backed-up media", error)
      } finally {
        task.connection?.disconnect()
        mediaHashes.remove(token)
      }
    }.start()
  }

  @ReactMethod
  fun inspectOrReleaseMedia(path: String, expected: String?, installFrom: String?, promise: Promise) {
    try {
      val roots = listOf(context.filesDir, context.cacheDir)
      val relativeRoot = roots.flatMap { listOf(it.absolutePath, it.canonicalPath) }
        .firstOrNull { path.startsWith(it + "/") }
        ?: throw IllegalArgumentException("Media is outside app storage")
      val parts = path.removePrefix(relativeRoot + "/").split("/")
      require(parts.all { it.isNotEmpty() && it != "." && it != ".." })
      var current = File(relativeRoot).canonicalFile
      for ((index, part) in parts.withIndex()) {
        current = File(current, part)
        val info = try {
          Os.lstat(current.path)
        } catch (error: ErrnoException) {
          if (installFrom == null || error.errno != OsConstants.ENOENT) throw error
          if (index < parts.lastIndex) {
            Os.mkdir(current.path, 448) // Owner-only directory, 0700.
          } else {
            require(installFrom.startsWith(context.filesDir.canonicalPath + "/Clarora/RestoreMedia/"))
            val source = Os.lstat(installFrom)
            require(OsConstants.S_ISREG(source.st_mode))
            Os.link(installFrom, current.path)
            promise.resolve(null)
            return
          }
          Os.lstat(current.path)
        }
        if (index < parts.lastIndex) {
          require(OsConstants.S_ISDIR(info.st_mode))
          continue
        }
        require(installFrom == null && OsConstants.S_ISREG(info.st_mode))
        val name = parts.last()
        val mediaExtension = name.substringAfterLast('.', "").lowercase() in releaseExtensions
        val restoredAttachment = parts.size >= 4 && parts[0] == "Clarora" && parts[1] == "Restore" &&
          parts[parts.lastIndex - 1] == "attachments" && name.matches(releaseAttachmentName)
        val canRelease = mediaExtension || restoredAttachment
        val nanos = if (android.os.Build.VERSION.SDK_INT >= 27) {
          ":${info.st_mtim.tv_nsec}:${info.st_ctim.tv_nsec}"
        } else ""
        val stamp = "${info.st_dev}:${info.st_ino}:${info.st_size}:${info.st_mtime}:${info.st_ctime}$nanos"
        if (expected != null) {
          require(canRelease && expected == stamp && info.st_nlink == 1L)
          Os.remove(current.path)
        }
        promise.resolve(Arguments.createMap().apply {
          putString("path", current.path)
          putString("stamp", stamp)
          putDouble("bytes", info.st_size.toDouble())
          putDouble("links", info.st_nlink.toDouble())
          putBoolean("canRelease", canRelease)
        })
      }
    } catch (error: ErrnoException) {
      if (error.errno == OsConstants.ENOENT && expected == null && installFrom == null) promise.resolve(null)
      else promise.reject("media_release_failed", "Could not access local media", error)
    } catch (error: Exception) {
      promise.reject("media_release_unsafe", "Local media is protected or has changed", error)
    }
  }

  /** Launch the camera app and save the full-resolution photo into Imports. */
  @ReactMethod
  fun captureImage(promise: Promise) {
    if (pendingCapture != null) {
      promise.reject("picker_busy", "已有拍照任务进行中")
      return
    }
    val activity = context.currentActivity
    if (activity == null) {
      promise.reject("picker_unavailable", "当前没有可用的 Android 窗口")
      return
    }
    val targetDirectory = File(context.filesDir, "Clarora/Imports")
    targetDirectory.mkdirs()
    val target = File(targetDirectory, "capture_${System.currentTimeMillis()}.jpg")
    val imageUri = androidx.core.content.FileProvider.getUriForFile(
      context, "${context.packageName}.fileprovider", target
    )
    pendingCapture = promise
    pendingCapturePath = target.absolutePath
    val intent = Intent(MediaStore.ACTION_IMAGE_CAPTURE).apply {
      putExtra(MediaStore.EXTRA_OUTPUT, imageUri)
      addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
    }
    activity.startActivityForResult(intent, REQUEST_CAPTURE_IMAGE)
  }

  @ReactMethod
  fun pickFile(type: String?, promise: Promise) {
    if (pendingPick != null) {
      promise.reject("picker_busy", "已有文件选择窗口正在打开")
      return
    }
    val activity = context.currentActivity
    if (activity == null) {
      promise.reject("picker_unavailable", "当前没有可用的 Android 窗口")
      return
    }
    pendingPick = promise
    val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
      addCategory(Intent.CATEGORY_OPENABLE)
      addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
      when (type) {
        "audio/*" -> this.type = "audio/*"
        // SRT/VTT files are often reported as application/x-subrip or
        // octet-stream, so a text/* filter hides them on many providers.
        "text/*" -> {
          this.type = "*/*"
          putExtra(
            Intent.EXTRA_MIME_TYPES,
            arrayOf("text/*", "application/x-subrip", "application/x-subtitle", "application/octet-stream")
          )
        }
        else -> this.type = "*/*"
      }
    }
    activity.startActivityForResult(intent, REQUEST_PICK_FILE)
  }

  @ReactMethod
  fun pickDirectory(promise: Promise) {
    // Android's Storage Access Framework returns a content:// tree URI. The
    // desktop directory-import format depends on normal recursive file paths,
    // so leave it unavailable rather than silently importing an incomplete set.
    promise.resolve(null)
  }

  override fun onActivityResult(activity: Activity, requestCode: Int, resultCode: Int, data: Intent?) {
    if (requestCode == REQUEST_CAPTURE_IMAGE) {
      val promise = pendingCapture
      pendingCapture = null
      val path = pendingCapturePath
      pendingCapturePath = null
      if (promise == null) return
      val file = if (path != null) File(path) else null
      if (resultCode != Activity.RESULT_OK || file == null || !file.exists() || file.length() == 0L) {
        file?.delete()
        promise.resolve(null)
        return
      }
      promise.resolve(Arguments.createMap().apply {
        putString("uri", Uri.fromFile(file).toString())
        putString("name", file.name)
      })
      return
    }
    if (requestCode != REQUEST_PICK_FILE) return
    val promise = pendingPick ?: return
    pendingPick = null
    val source = data?.data
    if (resultCode != Activity.RESULT_OK || source == null) {
      promise.resolve(null)
      return
    }
    try {
      val name = safeName(displayName(source) ?: "imported-file")
      val targetDirectory = File(context.filesDir, "Clarora/Imports")
      targetDirectory.mkdirs()
      val target = File(targetDirectory, "${System.currentTimeMillis()}_$name")
      val knownSize = runCatching {
        context.contentResolver.openAssetFileDescriptor(source, "r")?.use { it.length }
      }.getOrNull() ?: -1L
      if (knownSize > MAX_IMPORT_BYTES) {
        promise.reject("file_too_large", "文件超过 512 MiB，无法导入")
        return
      }
      if (knownSize > 0 && targetDirectory.usableSpace < knownSize + 16L * 1024 * 1024) {
        promise.reject("file_no_space", "存储空间不足，无法导入该文件")
        return
      }
      Thread {
        try {
          var total = 0L
          context.contentResolver.openInputStream(source).use { input ->
            if (input == null) throw IllegalStateException("无法读取所选文件")
            FileOutputStream(target).use { output ->
              val buffer = ByteArray(64 * 1024)
              while (true) {
                val count = input.read(buffer)
                if (count < 0) break
                total += count
                if (total > MAX_IMPORT_BYTES) {
                  throw IllegalStateException("文件超过 512 MiB，无法导入")
                }
                output.write(buffer, 0, count)
              }
            }
          }
          promise.resolve(Arguments.createMap().apply {
            putString("uri", Uri.fromFile(target).toString())
            putString("name", name)
          })
        } catch (error: Exception) {
          target.delete()
          promise.reject("file_copy_error", error.message, error)
        }
      }.start()
    } catch (error: Exception) {
      promise.reject("file_copy_error", error.message, error)
    }
  }

  override fun onNewIntent(intent: Intent) = Unit

  private fun safeName(raw: String): String {
    val cleaned = raw
      .replace(Regex("[\\\\/:*?\"<>|\u0000-\u001F]"), "_")
      .trim()
      .trim('.')
      .take(120)
    return if (cleaned.isEmpty() || cleaned == "." || cleaned == "..") "imported-file" else cleaned
  }

  private fun displayName(uri: android.net.Uri): String? {
    var cursor: Cursor? = null
    return try {
      cursor = context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
      if (cursor?.moveToFirst() == true) cursor.getString(0) else null
    } finally {
      cursor?.close()
    }
  }

  private companion object {
    const val REQUEST_PICK_FILE = 7301
    const val REQUEST_CAPTURE_IMAGE = 7302
    const val MAX_IMPORT_BYTES = 512L * 1024 * 1024
  }
}
