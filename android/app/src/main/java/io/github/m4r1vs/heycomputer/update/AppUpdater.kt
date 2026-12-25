package io.github.m4r1vs.heycomputer.update

import io.github.m4r1vs.heycomputer.data.EnrollmentState
import java.io.File
import java.io.IOException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.sync.Mutex

sealed interface UpdateStatus {
    data object Unknown : UpdateStatus
    data object Checking : UpdateStatus
    data object UpToDate : UpdateStatus

    /** The server publishes no app, or is too old to say which one. */
    data object NotOffered : UpdateStatus

    /** The user has not allowed this app to install apps. */
    data object NotAllowed : UpdateStatus
    data class Downloading(val percent: Int) : UpdateStatus

    /** Downloaded, and installed as soon as nobody uses the phone. */
    data object Waiting : UpdateStatus
    data object Installing : UpdateStatus

    /** Android did not install it silently and asks the user. */
    data object NeedsConfirmation : UpdateStatus
    data class Failed(val message: String) : UpdateStatus
}

enum class UpdateTrigger {
    /** The phone has connected to the server, which a deployment restarts. */
    CONNECTED,
    DAILY,

    /** The button in Setup. Does not wait for the phone to be idle, and works with the switch off. */
    USER,
}

/** What the updater needs from Android. */
interface UpdatePlatform {
    /** SHA-256 of the installed APK. */
    suspend fun installedHash(): String

    fun canInstall(): Boolean

    /** Whether it disturbs nobody when the app is killed now, which is what an installation does. */
    fun isIdle(): Boolean

    /** Hands the APK to Android. The outcome arrives at [AppUpdater.onNotInstalled], or this process ends. */
    suspend fun install(apk: File)

    /** Android also reports the end of an installation that was taken back or replaced. */
    fun isCurrent(sessionId: Int): Boolean

    /** Takes back an installation that still waits for the user. */
    suspend fun withdraw()
}

/**
 * Keeps the app at the build its server publishes, whether that is newer or, after a rollback of the
 * server, older. Runs in [UpdateJobService], or from Setup.
 */
class AppUpdater(
    private val enrollment: StateFlow<EnrollmentState>,
    private val server: UpdateServer,
    private val platform: UpdatePlatform,
    private val downloads: File,
) {
    private val _status = MutableStateFlow<UpdateStatus>(UpdateStatus.Unknown)
    val status: StateFlow<UpdateStatus> = _status.asStateFlow()

    private val running = Mutex()

    @Volatile
    private var handedOver: String? = null

    /** A build that Android did not install. Not offered again at every reconnect, which are many a day. */
    @Volatile
    private var refused: String? = null

    /** The last installation was asked for in Setup, so its question may open over the app. */
    @Volatile
    var isUserWaiting = false
        private set

    /** Returns whether to run again soon. */
    suspend fun run(trigger: UpdateTrigger): Boolean {
        val state = enrollment.value
        if (!state.isEnrolled) return false
        if (trigger != UpdateTrigger.USER && !state.autoUpdateEnabled) return false
        if (!running.tryLock()) return false
        val before = _status.value
        try {
            _status.value = UpdateStatus.Checking
            val published = server.publishedHash(state.dashboardBaseUrl)
            if (published == null) {
                _status.value = UpdateStatus.NotOffered
                return false
            }
            if (published == platform.installedHash()) {
                downloads.deleteRecursively()
                // The server may have gone back to this build after the user was asked about another.
                platform.withdraw()
                _status.value = UpdateStatus.UpToDate
                return false
            }
            if (published == refused && trigger == UpdateTrigger.CONNECTED) {
                _status.value = before
                return false
            }
            if (!platform.canInstall()) {
                _status.value = UpdateStatus.NotAllowed
                return false
            }
            _status.value = UpdateStatus.Downloading(0)
            val apk = server.fetchApk(state.dashboardBaseUrl, published, downloads) { percent ->
                _status.value = UpdateStatus.Downloading(percent)
            }
            if (trigger != UpdateTrigger.USER && !platform.isIdle()) {
                _status.value = UpdateStatus.Waiting
                return true
            }
            handedOver = published
            isUserWaiting = trigger == UpdateTrigger.USER
            _status.value = UpdateStatus.Installing
            platform.install(apk)
            return false
        } catch (e: CancellationException) {
            _status.value = UpdateStatus.Unknown
            throw e
        } catch (e: IOException) {
            _status.value = UpdateStatus.Failed(e.message ?: "The server could not be reached")
            return trigger != UpdateTrigger.USER
        } finally {
            running.unlock()
        }
    }

    /**
     * Android asks the user ([message] is `null`) or has refused the APK. Returns whether this is
     * about the current installation.
     */
    fun onNotInstalled(sessionId: Int, message: String?): Boolean {
        if (!platform.isCurrent(sessionId)) return false
        refused = handedOver
        _status.value = if (message == null) UpdateStatus.NeedsConfirmation else UpdateStatus.Failed(message)
        return true
    }
}
