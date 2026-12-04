package dev.secrettunnel.android

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import android.os.Bundle
import android.os.CancellationSignal
import android.view.Gravity
import android.view.WindowManager
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import androidx.core.view.WindowCompat

/** Not exported. Authorizes a real Keystore operation, never a GUI-only authentication flag. */
class AppUnlockActivity:Activity() {
    private lateinit var vault:DeviceKeyVault
    private lateinit var message:TextView
    private lateinit var unlock:Button
    private var cancellation:CancellationSignal?=null
    private var working=false
    override fun attachBaseContext(base:Context) {
        val configuration=android.content.res.Configuration(base.resources.configuration)
        configuration.setLocale(AppLocalization.language.locale)
        super.attachBaseContext(base.createConfigurationContext(configuration))
    }
    override fun onCreate(state:Bundle?) {
        val dark=SettingsStore(this).appearance.isDark(resources.configuration)
        setTheme(if(dark)R.style.Theme_SecretTunnel_Dark else R.style.Theme_SecretTunnel_Light)
        super.onCreate(state)
        window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        vault=DeviceKeyVault(this)
        val palette=if(dark)Palette.dark else Palette.light
        window.statusBarColor=palette.background;window.navigationBarColor=palette.background
        WindowCompat.getInsetsController(window,window.decorView).apply { isAppearanceLightStatusBars=!dark;isAppearanceLightNavigationBars=!dark }
        fun dp(value:Int)=(value*resources.displayMetrics.density).toInt()
        val body=LinearLayout(this).apply {
            orientation=LinearLayout.VERTICAL;gravity=Gravity.CENTER_VERTICAL
            setPadding(dp(24),dp(32),dp(24),dp(32));setBackgroundColor(palette.background)
        }
        body.addView(TextView(this).apply { text="Secret Tunnel";textSize=28f;setTextColor(palette.text) })
        message=TextView(this).apply {
            text=tr("Подтвердите доступ к SSH-ключам отпечатком или кодом устройства. Работающий туннель продолжит работу в фоне.")
            textSize=16f;setTextColor(palette.muted);setPadding(0,dp(20),0,dp(20))
            accessibilityLiveRegion=android.view.View.ACCESSIBILITY_LIVE_REGION_POLITE
        }
        body.addView(message)
        unlock=Button(this).apply { text=tr("Разблокировать ключи");minHeight=dp(48);setOnClickListener { authenticate() } }
        body.addView(unlock,LinearLayout.LayoutParams(-1,-2))
        body.addView(Button(this).apply { text=tr("Закрыть");minHeight=dp(48);setOnClickListener { finish() } },LinearLayout.LayoutParams(-1,-2))
        setContentView(android.widget.ScrollView(this).apply { isFillViewport=true;addView(body) })
        if(state==null)unlock.post { authenticate() }
    }

    private fun authenticate() {
        if(working||isFinishing||isDestroyed)return
        if(Build.VERSION.SDK_INT<30) { message.text=tr("Для защиты нужен Android 11 или новее и PIN, пароль или графический ключ устройства.");return }
        val mode=intent.getStringExtra("mode")?:"unlock"
        if(mode=="unlock"&&!vault.enabled) { finish();return }
        TunnelStartAuthorization.revoke()
        working=true;unlock.isEnabled=false
        Thread {
            val prepared=runCatching { when(mode) { "enable" -> vault.prepareEnable();"reset" -> vault.prepareReset();else -> vault.prepareUnlock() } }
            runOnUiThread {
                if(isFinishing||isDestroyed)return@runOnUiThread
                prepared.onFailure { failed() }.onSuccess { cipher ->
                    val signal=CancellationSignal();cancellation=signal
                    val prompt=BiometricPrompt.Builder(this)
                        .setTitle(tr("SSH-ключи Secret Tunnel"))
                        .setSubtitle(tr("Отпечаток или код блокировки устройства"))
                        .setAllowedAuthenticators(DeviceKeyVault.AUTHENTICATORS).build()
                    prompt.authenticate(BiometricPrompt.CryptoObject(cipher),signal,mainExecutor,object:BiometricPrompt.AuthenticationCallback() {
                        override fun onAuthenticationError(code:Int,error:CharSequence) {
                            working=false;unlock.isEnabled=true
                            message.text=tr("Доступ к SSH-ключам не подтверждён. Повторите проверку или вернитесь в приложение.")
                        }
                        override fun onAuthenticationSucceeded(result:BiometricPrompt.AuthenticationResult) {
                            if(isFinishing||isDestroyed)return
                            val authenticated=result.cryptoObject?.cipher ?: run { failed();return }
                            message.text=tr("Открываем защищённое хранилище…")
                            Thread {
                                val completed=runCatching {
                                    when(mode) {
                                        "enable" -> vault.finishEnable(authenticated)
                                        "reset" -> vault.finishReset(authenticated)
                                        "disable" -> vault.disable(authenticated)
                                        else -> vault.finishUnlock(authenticated)
                                    }
                                    restoreKeys()
                                }
                                runOnUiThread {
                                    if(isFinishing||isDestroyed)return@runOnUiThread
                                    completed.onSuccess {
                                        if(mode!="disable")TunnelStartAuthorization.grant()
                                        proceed()
                                    }.onFailure { vault.forgetSession();failed() }
                                }
                            }.start()
                        }
                    })
                }
            }
        }.start()
    }
    private fun restoreKeys() {
        val failures=SshKeyAccess.restoreSaved(this)
        if(failures>0)runOnUiThread {
            android.widget.Toast.makeText(this,tr("Не все SSH-ключи разблокированы. Введите парольную фразу в редакторе сервера."),android.widget.Toast.LENGTH_LONG).show()
        }
    }
    private fun failed() {
        working=false;unlock.isEnabled=true
        message.text=tr("Не удалось открыть хранилище. В настройках можно восстановить доступ и заново ввести SSH-фразы. Серверы останутся.")
    }
    private fun proceed() {
        setResult(RESULT_OK);finish()
    }
    override fun onDestroy() { cancellation?.cancel();if(::vault.isInitialized)runCatching { vault.cancelEnrollment() };super.onDestroy() }
}
