package com.bindal.edots

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.core.content.FileProvider
import androidx.core.content.pm.PackageInfoCompat
import org.json.JSONObject
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest

/** A newer app from the dashboard's own address: loaded into the private cache, checked, then Android asks the person. */
object AppUpdates {
    @Volatile private var busy = false

    /** What is published: {version, build, size, sha256, published}, with `newer`. Not on the main thread. */
    fun latest(): JSONObject {
        val said = open("/api/app").run { try { check(responseCode == 200) { "The update could not be looked up. Try again." }; inputStream.bufferedReader().use { it.readText() } } finally { disconnect() } }
        return JSONObject(said).apply { put("newer", optLong("build") > BuildConfig.VERSION_CODE) }
    }

    /** "installer": Android asks now; "permission": the person has to allow installing first. Not on the main thread. */
    fun install(activity: Activity): String {
        if (Build.VERSION.SDK_INT >= 26 && !activity.packageManager.canRequestPackageInstalls()) {
            activity.startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${activity.packageName}")))
            return "permission"
        }
        synchronized(this) { check(!busy) { "The update is already being loaded." }; busy = true }
        val file = File(File(activity.cacheDir, "updates").apply { mkdirs() }, "eDots.apk")
        try {
            val newest = latest()
            check(newest.getBoolean("newer")) { "This is the newest version." }
            load(file, newest.getLong("size"), newest.getString("sha256"))
            val inside = activity.packageManager.getPackageArchiveInfo(file.path, 0)
            check(inside?.packageName == activity.packageName && PackageInfoCompat.getLongVersionCode(inside!!) == newest.getLong("build")) { "The update is not the app it should be." }
            activity.startActivity(Intent(Intent.ACTION_VIEW).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                .setDataAndType(FileProvider.getUriForFile(activity, "${activity.packageName}.updates", file), "application/vnd.android.package-archive"))
            return "installer"
        } catch (e: Exception) {
            file.delete()
            throw e
        } finally { busy = false }
    }

    private fun load(file: File, size: Long, expected: String) {
        val from = open("/app")
        try {
            check(from.responseCode == 200) { "The update could not be loaded. Try again." }
            val hash = MessageDigest.getInstance("SHA-256")
            var received = 0L
            from.inputStream.use { input -> file.outputStream().use { output ->
                val buffer = ByteArray(65536)
                while (true) {
                    val n = input.read(buffer)
                    if (n < 0) break
                    received += n
                    check(received <= size) { "The update did not arrive as it was published. Try again." }
                    hash.update(buffer, 0, n)
                    output.write(buffer, 0, n)
                }
            } }
            check(received == size && hash.digest().joinToString("") { "%02x".format(it) } == expected) { "The update did not arrive as it was published. Try again." }
        } finally { from.disconnect() }
    }

    private fun open(path: String) = (URL(BuildConfig.HOME + path).openConnection() as HttpURLConnection).apply {
        instanceFollowRedirects = false
        connectTimeout = 30_000
        readTimeout = 60_000
    }
}
