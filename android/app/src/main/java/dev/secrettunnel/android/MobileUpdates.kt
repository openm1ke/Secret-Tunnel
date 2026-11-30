package dev.secrettunnel.android

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInfo
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.core.content.FileProvider
import java.io.File
import java.util.concurrent.Executors

internal object MobileUpdates {
    data class Status(
        val release: AppRelease? = null,
        val checking: Boolean = false,
        val downloading: Boolean = false,
        val verifying: Boolean = false,
        val received: Long = 0,
        val ready: Boolean = false,
        val error: String = "",
    )

    private val worker = Executors.newSingleThreadExecutor()
    private var checkedOnStartup = false
    @Volatile var status = Status()
        private set

    fun proxy(): Int? = TunnelVpnService.connectedSocksPort

    fun check(automatic: Boolean = false) {
        if (automatic && checkedOnStartup) return
        if (status.checking || status.downloading || status.verifying) return
        checkedOnStartup = true
        val port = proxy()
        val previous = status
        status = previous.copy(checking = true, error = "")
        worker.execute {
            status = try {
                val release = ReleaseUpdates.latest(port, tv = BuildConfig.FLAVOR == "tv")
                if (previous.release == release) previous.copy(error = "")
                else Status(release = release)
            } catch (error: Exception) {
                previous.copy(error = error.message ?: tr("Не удалось проверить обновления"))
            }
        }
    }

    fun download(context: Context) {
        if (status.checking || status.downloading || status.verifying) return
        val release = status.release ?: return
        val asset = release.apk ?: return
        val app = context.applicationContext
        val port = proxy()
        status = Status(release, downloading = true)
        worker.execute {
            val apk = apkFile(app)
            val temporary = File(apk.parentFile, "download.part.apk")
            status = try {
                require(compareReleaseVersions(release.version, installedVersion(app)) > 0) { tr("Новая версия не найдена") }
                check(apk.parentFile?.let { it.isDirectory || it.mkdirs() } == true) {
                    tr("Не удалось создать каталог для обновления")
                }
                ReleaseUpdates.removeDownload(apk)
                ReleaseUpdates.download(release, asset, temporary, port) { received ->
                    status = status.copy(received = received)
                }
                stageVerifiedApk(app, temporary, release.version)
                Status(release, ready = true)
            } catch (error: Exception) {
                Status(release, error = error.message ?: tr("Не удалось скачать обновление"))
            } finally {
                ReleaseUpdates.removeDownload(temporary)
            }
        }
    }

    fun install(activity: Activity, requestCode: Int) {
        val release = status.release ?: return
        if (status.verifying || status.checking || status.downloading) return
        check(status.ready) { tr("Сначала скачайте обновление") }
        val apk = apkFile(activity)
        if (!apk.isFile) {
            status = Status(release, error = tr("Файл обновления удалён. Скачайте его заново."))
            return
        }
        status = status.copy(verifying = true)
        worker.execute {
            try { openInstaller(activity, requestCode, release.version) }
            catch (error: Exception) {
                status = Status(release, error = error.message ?: tr("Не удалось установить обновление"))
            }
        }
    }

    fun stageVerifiedApk(context: Context, source: File, version: String) {
        ReleaseUpdates.verifyFile(source, version, "SecretTunnel-$version-${if (BuildConfig.FLAVOR == "tv") "android-tv" else "android"}.apk")
        verifyApk(context, source, version)
        val destination = apkFile(context)
        check(destination.parentFile?.let { it.isDirectory || it.mkdirs() } == true &&
            source.renameTo(destination)) { tr("Не удалось сохранить обновление") }
        ReleaseUpdates.evidenceFiles(source).zip(ReleaseUpdates.evidenceFiles(destination)).forEach { (from, to) ->
            check(from.renameTo(to)) { tr("Не удалось сохранить обновление") }
        }
    }

    fun openInstaller(activity: Activity, requestCode: Int, version: String = checkNotNull(status.release).version) {
        check(android.os.Looper.myLooper() != android.os.Looper.getMainLooper())
        verifyStagedApk(activity, version)
        activity.runOnUiThread {
            if (activity.isFinishing || activity.isDestroyed) {
                status = status.copy(verifying = false)
                return@runOnUiThread
            }
            try {
                if (!activity.packageManager.canRequestPackageInstalls()) {
                    activity.startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                        Uri.parse("package:${activity.packageName}")))
                } else {
                    val uri = FileProvider.getUriForFile(activity, "${activity.packageName}.updates", apkFile(activity))
                    @Suppress("DEPRECATION")
                    activity.startActivityForResult(Intent(Intent.ACTION_INSTALL_PACKAGE, uri)
                        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                        .putExtra(Intent.EXTRA_RETURN_RESULT, true), requestCode)
                }
                status = status.copy(verifying = false)
            } catch (error: Exception) {
                status = Status(status.release, error = error.message ?: tr("Не удалось установить обновление"))
            }
        }
    }

    private fun verifyStagedApk(context: Context, version: String) {
        val name = "SecretTunnel-$version-${if (BuildConfig.FLAVOR == "tv") "android-tv" else "android"}.apk"
        ReleaseUpdates.verifyFile(apkFile(context), version, name)
        verifyApk(context, apkFile(context), version)
    }

    private fun apkFile(context: Context) = File(context.cacheDir, "app-update/update.apk")

    @Suppress("DEPRECATION")
    fun versionName(context: Context): String =
        context.packageManager.getPackageInfo(context.packageName, 0).versionName.orEmpty()

    fun installedVersion(context: Context): String = versionName(context).substringBefore('-')

    @Suppress("DEPRECATION")
    private fun verifyApk(context: Context, apk: File, version: String) {
        val manager = context.packageManager
        val flag = if (Build.VERSION.SDK_INT >= 28) PackageManager.GET_SIGNING_CERTIFICATES else PackageManager.GET_SIGNATURES
        val current = manager.getPackageInfo(context.packageName, flag)
        val candidate = manager.getPackageArchiveInfo(apk.absolutePath, flag)
            ?: error(tr("Android не распознал скачанный APK"))
        require(candidate.packageName == context.packageName && candidate.versionName == version) {
            tr("Скачанный APK предназначен для другой сборки или версии Secret Tunnel")
        }
        fun versionCode(info: PackageInfo) =
            if (Build.VERSION.SDK_INT >= 28) info.longVersionCode else info.versionCode.toLong()
        require(versionCode(candidate) > versionCode(current)) { tr("Код скачанной версии не новее установленного") }
        fun signers(info: PackageInfo) = if (Build.VERSION.SDK_INT >= 28)
            info.signingInfo?.apkContentsSigners.orEmpty().toSet() else info.signatures.orEmpty().toSet()
        val currentSigners = signers(current)
        val candidateSigners = signers(candidate)
        require(currentSigners.isNotEmpty() && (currentSigners == candidateSigners ||
            (Build.VERSION.SDK_INT >= 28 && currentSigners.size == 1 && candidateSigners.size == 1 &&
                candidate.signingInfo?.signingCertificateHistory?.contains(currentSigners.single()) == true))) {
            tr("Подпись APK отличается от подписи установленного приложения")
        }
    }
}
