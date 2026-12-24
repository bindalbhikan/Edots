package com.bindal.edots

import android.Manifest
import android.annotation.SuppressLint
import android.app.DownloadManager
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Bundle
import android.os.Environment
import android.view.Gravity
import android.view.View
import android.webkit.CookieManager
import android.webkit.PermissionRequest
import android.webkit.URLUtil
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.Button
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.OnBackPressedCallback
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.ContextCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.webkit.WebViewFeature
import com.bindal.edots.agent.AgentPrefs
import com.bindal.edots.sms.SmsPrefs

/** The eDots dashboard's own page, so app and dashboard are always the same; Bridge.kt is what only the phone can do. */
class MainActivity : ComponentActivity() {
    private lateinit var page: WebView
    private lateinit var offline: View
    private lateinit var doing: TextView
    private var bridge: Bridge? = null
    private var broken = false
    private var asked: (() -> Unit)? = null
    private var chosen: ValueCallback<Array<Uri>>? = null

    private val permissions = registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { asked?.also { asked = null }?.invoke() }
    private val files = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        chosen?.onReceiveValue(WebChromeClient.FileChooserParams.parseResult(it.resultCode, it.data))
        chosen = null
    }

    /** Behind the clock and the system's bar: the page's own ground, also when its look is not the phone's. */
    fun ground(light: Boolean) { val c = android.graphics.Color.parseColor(if (light) "#F1F6F3" else "#0E1815"); page.setBackgroundColor(c); (page.parent as? View)?.setBackgroundColor(c) }

    fun granted(permission: String) = ContextCompat.checkSelfPermission(this, permission) == PackageManager.PERMISSION_GRANTED
    fun ask(wanted: List<String>, then: () -> Unit) {
        val missing = wanted.filterNot(::granted)
        if (missing.isEmpty()) return then()
        asked?.invoke()
        asked = then
        permissions.launch(missing.toTypedArray())
    }

    @SuppressLint("SetJavaScriptEnabled")
    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        KeepAlive.ensure(this, "app opened")      // SMS and Agent mode come back if the phone had stopped them
        page = WebView(this).apply { setBackgroundColor(getColor(R.color.ground)) }
        offline = noInternet()
        val all = FrameLayout(this).apply { addView(page); addView(offline) }
        setContentView(all)
        ViewCompat.setOnApplyWindowInsetsListener(all) { view, insets ->
            val i = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout() or WindowInsetsCompat.Type.ime())
            view.setPadding(i.left, i.top, i.right, i.bottom)
            WindowInsetsCompat.CONSUMED
        }
        WebView.setWebContentsDebuggingEnabled(BuildConfig.DEBUG || BuildConfig.TRIAL)
        page.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            allowFileAccess = false
            allowContentAccess = false
            userAgentString += " eDotsApp/${BuildConfig.VERSION_NAME}"
        }
        page.webViewClient = Pages()
        page.webChromeClient = Asks()
        page.setDownloadListener { url, agent, how, type, _ -> download(url, agent, how, type) }
        if (WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) bridge = Bridge(this, page).also { it.attach() }
        else Toast.makeText(this, "Update \"Android System WebView\" in the Play Store: this app needs a newer one.", Toast.LENGTH_LONG).show()
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() { if (page.canGoBack() && !broken) page.goBack() else moveTaskToBack(true) }
        })
        if (savedInstanceState == null || page.restoreState(savedInstanceState) == null) page.loadUrl(BuildConfig.HOME + "/")
    }

    override fun onSaveInstanceState(outState: Bundle) { super.onSaveInstanceState(outState); page.saveState(outState) }
    override fun onPause() { super.onPause(); bridge?.quiet(); CookieManager.getInstance().flush() }       // stays signed in
    override fun onResume() { super.onResume(); if (broken) tell() }
    override fun onWindowFocusChanged(hasFocus: Boolean) { super.onWindowFocusChanged(hasFocus); if (hasFocus) page.post { bridge?.bars() } }
    override fun onDestroy() { bridge?.quiet(); page.destroy(); super.onDestroy() }

    private inner class Pages : WebViewClient() {
        override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
            if (sameSite(request.url)) return false
            if (request.isForMainFrame && request.url.scheme in listOf("https", "http", "mailto", "tel"))
                try { startActivity(Intent(Intent.ACTION_VIEW, request.url)) } catch (_: Exception) { Toast.makeText(this@MainActivity, "No app on this phone opens that.", Toast.LENGTH_SHORT).show() }
            return true
        }
        override fun onPageStarted(view: WebView, url: String, favicon: android.graphics.Bitmap?) { broken = false }
        override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) { if (request.isForMainFrame) { broken = true; tell() } }
        override fun onPageFinished(view: WebView, url: String) { offline.visibility = if (broken) View.VISIBLE else View.GONE; page.visibility = if (broken) View.INVISIBLE else View.VISIBLE }
        // the page's process was ended to free memory: a new one, instead of a closed app
        override fun onRenderProcessGone(view: WebView, detail: android.webkit.RenderProcessGoneDetail): Boolean { recreate(); return true }
    }

    private inner class Asks : WebChromeClient() {
        override fun onPermissionRequest(request: PermissionRequest) {
            val listen = request.resources.filter { it == PermissionRequest.RESOURCE_AUDIO_CAPTURE }
            if (listen.isEmpty() || !sameSite(request.origin)) return request.deny()
            ask(listOf(Manifest.permission.RECORD_AUDIO)) { if (granted(Manifest.permission.RECORD_AUDIO)) request.grant(listen.toTypedArray()) else request.deny() }
        }
        override fun onShowFileChooser(view: WebView, answer: ValueCallback<Array<Uri>>, how: FileChooserParams): Boolean {
            chosen?.onReceiveValue(null)
            chosen = answer
            return try { files.launch(how.createIntent()); true } catch (_: Exception) { chosen = null; false }
        }
    }

    private fun sameSite(url: Uri) = Uri.parse(BuildConfig.HOME).let { it.scheme == url.scheme && it.authority == url.authority }

    /** A file of the page, with the person's own sign-in; one from another address never gets it. */
    private fun download(url: String, agent: String?, how: String?, type: String?) {
        val from = Uri.parse(url)
        if (!sameSite(from)) return
        val name = URLUtil.guessFileName(url, how, type)
        try {
            getSystemService(DownloadManager::class.java).enqueue(DownloadManager.Request(from).setTitle(name).setMimeType(type)
                .addRequestHeader("Cookie", CookieManager.getInstance().getCookie(url).orEmpty()).addRequestHeader("User-Agent", agent.orEmpty())
                .setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED)
                .apply { if (android.os.Build.VERSION.SDK_INT >= 29) setDestinationInExternalPublicDir(Environment.DIRECTORY_DOWNLOADS, name) else setDestinationInExternalFilesDir(this@MainActivity, Environment.DIRECTORY_DOWNLOADS, name) })
            Toast.makeText(this, "Saving $name", Toast.LENGTH_SHORT).show()
        } catch (_: Exception) { Toast.makeText(this, "$name could not be saved.", Toast.LENGTH_LONG).show() }
    }

    private fun tell() {
        val now = listOfNotNull(
            if (SmsPrefs.isOn(this)) "SMS is on. What arrives now is sent when the internet is back." else null,
            if (AgentPrefs.isOn(this)) "Agent mode is on and goes on by itself." else null)
        doing.text = now.joinToString("\n")
        doing.visibility = if (now.isEmpty()) View.GONE else View.VISIBLE
    }

    private fun noInternet(): View {
        val dp = resources.displayMetrics.density
        fun text(words: String, size: Float, color: Int) = TextView(this).apply { text = words; textSize = size; setTextColor(getColor(color)); setPadding(0, 0, 0, (12 * dp).toInt()) }
        doing = text("", 15f, R.color.quiet)
        return LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER_VERTICAL
            setBackgroundColor(getColor(R.color.ground))
            setPadding((28 * dp).toInt(), 0, (28 * dp).toInt(), 0)
            addView(text("eDots cannot be reached", 24f, R.color.ink).apply { ViewCompat.setAccessibilityHeading(this, true) })
            addView(text("Check this phone's internet, then try again.", 16f, R.color.quiet))
            addView(doing)
            addView(Button(this@MainActivity).apply {
                text = "Try again"; isAllCaps = false; setTextColor(getColor(R.color.on_brand)); backgroundTintList = android.content.res.ColorStateList.valueOf(getColor(R.color.brand))
                setOnClickListener { page.reload() }
            }, LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT))
            visibility = View.GONE
        }
    }
}
