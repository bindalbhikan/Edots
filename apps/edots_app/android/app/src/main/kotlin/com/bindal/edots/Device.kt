package com.bindal.edots

import android.annotation.SuppressLint
import android.content.Context
import android.os.Build
import android.provider.Settings
import java.security.MessageDigest
import java.util.UUID

/** Which phone this is: the same after the app is removed and installed again, so a phone is one entry in eDots. */
object Device {
    private const val LETTERS = "23456789ABCDEFGHJKLMNPQRSTUVWXYZ"
    val model: String get() = "${Build.MANUFACTURER} ${Build.MODEL}".trim().take(80)

    /** 32 hex digits. It works like a secret: a person only ever sees the code made from it. */
    @SuppressLint("HardwareIds")      // Android's own id for this app on this phone, never the phone's number
    @Synchronized
    fun id(context: Context): String {
        val android = Settings.Secure.getString(context.contentResolver, Settings.Secure.ANDROID_ID).orEmpty()
        if (android.isNotEmpty()) return hash("edots-device:$android").take(32)
        val kept = context.applicationContext.getSharedPreferences("edots_device", Context.MODE_PRIVATE)
        return kept.getString("id", null) ?: UUID.randomUUID().toString().replace("-", "").also { kept.edit().putString("id", it).commit() }
    }

    /** The code people compare, made as worker/guard.js deviceOf makes it. */
    fun code(id: String): String {
        val letters = hash("edots-code:$id").take(16).chunked(2).map { LETTERS[it.toInt(16) and 31] }.joinToString("")
        return letters.take(4) + "-" + letters.drop(4)
    }

    fun hash(text: String) = MessageDigest.getInstance("SHA-256").digest(text.toByteArray()).joinToString("") { "%02x".format(it) }
}
