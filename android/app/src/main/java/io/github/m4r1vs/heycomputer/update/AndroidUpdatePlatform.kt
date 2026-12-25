package io.github.m4r1vs.heycomputer.update

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.os.PowerManager
import io.github.m4r1vs.heycomputer.data.ActiveTurnSnapshot
import java.io.File
import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.withContext

class AndroidUpdatePlatform(
    private val context: Context,
    private val activeTurn: StateFlow<ActiveTurnSnapshot?>,
) : UpdatePlatform {
    // The process does not outlive a change of its APK.
    @Volatile
    private var installedHash: String? = null

    @Volatile
    private var currentSession: Int? = null

    override suspend fun installedHash(): String = installedHash ?: withContext(Dispatchers.IO) {
        File(context.applicationInfo.sourceDir).inputStream().use { UpdateServer.sha256(it) }
    }.also { installedHash = it }

    override fun canInstall(): Boolean = context.packageManager.canRequestPackageInstalls()

    // Not Android's `InstallConstraints.GENTLE_UPDATE`: it counts an app with network traffic as in
    // use, and the WebSocket always has some.
    override fun isIdle(): Boolean {
        val turn = activeTurn.value
        val isTurnRunning = turn != null && (turn.isStreaming || turn.pendingQuestion != null)
        return !isTurnRunning && !context.getSystemService(PowerManager::class.java).isInteractive
    }

    override suspend fun install(apk: File) = withContext(Dispatchers.IO) {
        val installer = context.packageManager.packageInstaller
        abandonSessions(installer)
        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL).apply {
            setAppPackageName(context.packageName)
            setSize(apk.length())
            setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
        }
        try {
            val sessionId = installer.createSession(params)
            currentSession = sessionId
            installer.openSession(sessionId).use { session ->
                session.openWrite("base.apk", 0, apk.length()).use { output ->
                    apk.inputStream().use { it.copyTo(output) }
                    session.fsync(output)
                }
                // Mutable, because Android adds the result to it.
                val result = PendingIntent.getBroadcast(
                    context,
                    0,
                    Intent(context, UpdateResultReceiver::class.java),
                    PendingIntent.FLAG_MUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                )
                session.commit(result.intentSender)
            }
        } catch (e: SecurityException) {
            throw IOException("Android refused the installation", e)
        } catch (e: IllegalStateException) {
            throw IOException("Android refused the installation", e)
        }
    }

    override fun isCurrent(sessionId: Int): Boolean = sessionId == currentSession

    override suspend fun withdraw() = withContext(Dispatchers.IO) {
        abandonSessions(context.packageManager.packageInstaller)
        UpdateResultReceiver.cancelQuestion(context)
    }

    // Those that wait for the user, or were interrupted.
    private fun abandonSessions(installer: PackageInstaller) {
        currentSession = null
        installer.mySessions.forEach { session ->
            try {
                installer.abandonSession(session.sessionId)
            } catch (_: SecurityException) {
                // It has just ended by itself.
            }
        }
    }
}
