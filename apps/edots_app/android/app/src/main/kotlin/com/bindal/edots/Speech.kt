package com.bindal.edots

import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import org.json.JSONObject

/** Writes down what is said, with the phone's own speech service: a WebView has none. All of it on the main thread. */
class Speech(private val context: Context) : RecognitionListener {
    private var service: SpeechRecognizer? = null
    private var tell: ((JSONObject) -> Unit)? = null

    fun start(tell: (JSONObject) -> Unit) {
        check(SpeechRecognizer.isRecognitionAvailable(context)) { "This phone has no speech service. Use the microphone of the keyboard." }
        end("")
        this.tell = tell
        service = SpeechRecognizer.createSpeechRecognizer(context).also {
            it.setRecognitionListener(this)
            it.startListening(Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
                .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                .putExtra(RecognizerIntent.EXTRA_LANGUAGE, "en-IN").putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true))
        }
    }
    fun stop() { service?.stopListening() }
    fun end(why: String) {
        service?.destroy()
        service = null
        val last = tell
        tell = null
        last?.invoke(JSONObject().put("over", true).put("why", why))
    }

    private fun heard(all: Bundle?) { all?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull()?.takeIf { it.isNotBlank() }?.let { tell?.invoke(JSONObject().put("text", it)) } }
    override fun onPartialResults(all: Bundle?) = heard(all)
    override fun onResults(all: Bundle?) { heard(all); end("") }
    override fun onError(error: Int) = end(when (error) {
        SpeechRecognizer.ERROR_NO_MATCH, SpeechRecognizer.ERROR_SPEECH_TIMEOUT -> "Nothing was heard. Try again."
        SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS -> "Allow the microphone for eDots to speak."
        SpeechRecognizer.ERROR_NETWORK, SpeechRecognizer.ERROR_NETWORK_TIMEOUT -> "No internet. Try again."
        SpeechRecognizer.ERROR_CLIENT -> ""
        else -> "The phone could not listen. Try again."
    })
    override fun onReadyForSpeech(params: Bundle?) = Unit
    override fun onBeginningOfSpeech() = Unit
    override fun onRmsChanged(rms: Float) = Unit
    override fun onBufferReceived(buffer: ByteArray?) = Unit
    override fun onEndOfSpeech() = Unit
    override fun onEvent(type: Int, params: Bundle?) = Unit
}
