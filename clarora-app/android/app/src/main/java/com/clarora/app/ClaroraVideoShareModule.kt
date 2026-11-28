package com.clarora.app

import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.os.Build
import android.view.textclassifier.TextClassifier
import com.facebook.react.bridge.Arguments
import com.facebook.react.bridge.Promise
import com.facebook.react.bridge.ReactApplicationContext
import com.facebook.react.bridge.ReactContextBaseJavaModule
import com.facebook.react.bridge.ReactMethod
import com.facebook.react.bridge.WritableMap
import com.facebook.react.modules.core.DeviceEventManagerModule
import java.util.UUID

/**
 * Receives ACTION_SEND text intents from the Android share sheet and exposes a
 * one-shot pending queue plus explicit clipboard reads to JS.
 *
 * The intent can arrive before React Native starts (cold launch) or through
 * onNewIntent (warm launch); the static holder bridges both cases.
 */
class ClaroraVideoShareModule(private val context: ReactApplicationContext) :
  ReactContextBaseJavaModule(context) {

  companion object {
    private const val EVENT_NAME = "ClaroraVideoShare"
    @Volatile
    private var instance: ClaroraVideoShareModule? = null

    private data class PendingShare(val id: String, val url: String, val title: String)

    private val pending = mutableListOf<PendingShare>()

    fun handleIntent(context: Context, intent: Intent?) {
      if (intent?.action != Intent.ACTION_SEND) return
      if (intent.type?.startsWith("text/") != true) return
      val text = intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString()?.trim().orEmpty()
      if (text.isEmpty()) return
      val title = intent.getCharSequenceExtra(Intent.EXTRA_SUBJECT)?.toString()?.trim().orEmpty()
      synchronized(pending) {
        pending.add(PendingShare(UUID.randomUUID().toString(), text, title))
      }
      // Emit a separate payload: passing a stored map through the bridge can
      // consume it before pendingShares serialises the queue.
      instance?.notifyJs()
    }
  }

  init {
    instance = this
    if (synchronized(pending) { pending.isNotEmpty() }) notifyJs()
  }

  override fun getName(): String = "RNMobileVideoShare"

  private fun notifyJs() {
    if (!context.hasActiveReactInstance()) return
    context
      .getJSModule(DeviceEventManagerModule.RCTDeviceEventEmitter::class.java)
      .emit(EVENT_NAME, Arguments.createMap())
  }

  @ReactMethod
  fun pendingShares(promise: Promise) {
    val array = Arguments.createArray()
    val first = synchronized(pending) { pending.firstOrNull() }
    first?.let {
      val map = Arguments.createMap().apply {
        putString("id", it.id)
        putString("url", it.url)
        if (it.title.isNotEmpty()) putString("title", it.title)
      }
      array.pushMap(map)
    }
    promise.resolve(array)
  }

  @ReactMethod
  fun ackShare(id: String) {
    // The JS sheet acknowledges the share only after the user dismisses it, so
    // a crash or a still-open sheet never silently loses the next share.
    synchronized(pending) {
      pending.removeAll { it.id == id }
    }
  }

  @ReactMethod
  fun hasClipboardUrl(promise: Promise) {
    // Describe the clip without reading its text: Android 12+ would show a
    // system "pasted from clipboard" toast if we read the content here.
    val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
    val description = clipboard?.primaryClipDescription
    if (description == null) {
      promise.resolve(false)
      return
    }
    val isText = description.hasMimeType(ClipDescription.MIMETYPE_TEXT_PLAIN) ||
      description.hasMimeType(ClipDescription.MIMETYPE_TEXT_HTML) ||
      description.hasMimeType(ClipDescription.MIMETYPE_TEXT_INTENT)
    if (!isText) {
      promise.resolve(false)
      return
    }
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S &&
      description.classificationStatus == ClipDescription.CLASSIFICATION_COMPLETE
    ) {
      val score = description.getConfidenceScore(TextClassifier.TYPE_URL)
      promise.resolve(score >= 0.5f)
      return
    }
    promise.resolve(true)
  }

  @ReactMethod
  fun getClipboardText(promise: Promise) {
    promise.resolve(clipboardText() ?: "")
  }

  @ReactMethod
  fun getClipboardChangeCount(promise: Promise) {
    val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
    val timestamp = clipboard?.primaryClipDescription?.timestamp ?: 0L
    // Use a double: Android timestamps are millis and exceed 32-bit Int.
    promise.resolve(timestamp.toDouble())
  }

  @ReactMethod
  fun getClipboardSnapshot(promise: Promise) {
    val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
    val before = clipboard?.primaryClipDescription?.timestamp ?: 0L
    val text = clipboardText() ?: ""
    val after = clipboard?.primaryClipDescription?.timestamp ?: 0L
    val verified = before > 0L && before == after
    val map = Arguments.createMap().apply {
      putString("text", if (verified) text else "")
      putDouble("changeCount", after.toDouble())
      putBoolean("verified", verified)
    }
    promise.resolve(map)
  }

  private fun clipboardText(): String? {
    val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager ?: return null
    val clip = clipboard.primaryClip ?: return null
    if (clip.itemCount == 0) return null
    return clip.getItemAt(0).coerceToText(context)?.toString()
  }
}
