package io.github.m4r1vs.heycomputer.ui

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import io.github.m4r1vs.heycomputer.MainRoute
import io.github.m4r1vs.heycomputer.data.ActiveTurnSnapshot
import io.github.m4r1vs.heycomputer.data.EnrollmentState
import io.github.m4r1vs.heycomputer.data.HeyComputerBackend
import io.github.m4r1vs.heycomputer.data.LoadedTurns
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.stt.OnDeviceSpeechController
import io.github.m4r1vs.heycomputer.ui.main.CardStack
import io.github.m4r1vs.heycomputer.ui.main.ConversationsScreen
import io.github.m4r1vs.heycomputer.ui.main.ThreadDetailScreen
import io.github.m4r1vs.heycomputer.ui.theme.HeyComputerTheme
import io.github.m4r1vs.heycomputer.wire.DeviceRecord
import io.github.m4r1vs.heycomputer.wire.HistoryActiveThread
import io.github.m4r1vs.heycomputer.wire.HistoryItem
import io.github.m4r1vs.heycomputer.wire.InputSource
import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.Reply
import io.github.m4r1vs.heycomputer.wire.TurnOrigin
import io.github.m4r1vs.heycomputer.wire.TurnRecord
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import java.io.IOException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch

/**
 * The conversations and their threads without a server, to look at the screens and the way between
 * them. Thread 1 has [LONG_THREAD_TURNS] turns; thread [RUNNING_THREAD] is still being answered.
 *
 *     adb root
 *     adb shell am start -S -n io.github.m4r1vs.heycomputer/.ui.ScreensGalleryActivity
 */
class ScreensGalleryActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val speech = OnDeviceSpeechController(applicationContext)
        setContent {
            HeyComputerTheme {
                Surface(Modifier.fillMaxSize()) {
                    val enrollment by GalleryBackend.enrollmentState.collectAsState()
                    val connection by GalleryBackend.connectionState.collectAsState()
                    var route by rememberSaveable(stateSaver = MainRoute.Saver) {
                        mutableStateOf(MainRoute.Conversations)
                    }
                    CardStack(
                        card = route as? MainRoute.ThreadDetail,
                        canGoBack = true,
                        onBack = { route = MainRoute.Conversations },
                        base = {
                            ConversationsScreen(
                                repository = GalleryBackend,
                                enrollmentState = enrollment,
                                connectionState = connection,
                                isVisible = route == MainRoute.Conversations,
                                onOpenConversation = { id, title -> route = MainRoute.ThreadDetail(id, title) },
                                onNewConversation = { route = MainRoute.ThreadDetail(null) },
                                onOpenSetup = {},
                            )
                        },
                    ) { thread ->
                        key(thread.conversationId) {
                            ThreadDetailScreen(
                                conversationId = thread.conversationId,
                                initialTitle = thread.title,
                                repository = GalleryBackend,
                                speechController = speech,
                                enrollmentState = enrollment,
                                connectionState = connection,
                                hasMicPermission = false,
                                onRequestMicPermission = {},
                                onNavigateBack = { route = MainRoute.Conversations },
                                onOpenSetup = {},
                            )
                        }
                    }
                }
            }
        }
    }
}

private const val LONG_THREAD_TURNS = 70
private const val RUNNING_THREAD = 1_000L

/** Outlives the activity, as the real one does. */
internal object GalleryBackend : HeyComputerBackend {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private var answering: Job? = null
    private var nextTurnId = 10_000L

    override val enrollmentState = MutableStateFlow(
        EnrollmentState(
            dashboardBaseUrl = "https://hc.example.com",
            apiBaseUrl = "https://api.hc.example.com",
            deviceId = "gallery",
            deviceName = "Gallery",
            activeKeyAlias = "none",
            certPem = "none",
        ),
    )
    override val connectionState = MutableStateFlow<WsConnectionState>(WsConnectionState.Connected("gallery", null))
    override val activeTurn = MutableStateFlow<ActiveTurnSnapshot?>(null)

    private val threads = buildMap {
        put(1L, MutableList(LONG_THREAD_TURNS) { turn(1L + it, 1L, "Question ${it + 1} of a long thread") })
        for (id in 100L..130L) {
            put(id, MutableList((id % 4 + 1).toInt()) { turn(id * 10 + it, id, "Short question ${it + 1}") })
        }
        put(RUNNING_THREAD, mutableListOf(turn(RUNNING_THREAD, RUNNING_THREAD, "What is on today?")))
    }.toMutableMap()

    private fun turn(id: Long, conversationId: Long, request: String) = TurnRecord(
        id = id,
        lane = Lane.THREAD,
        status = TurnStatus.COMPLETED,
        profile = "fast",
        conversationId = conversationId,
        createdAtMs = id,
        request = request,
        answer = answerTo(request),
    )

    private fun answerTo(request: String) =
        "**$request**: here is a short answer.\n\n- one thing\n- another thing\n\n" +
            "And a sentence that is long enough to run over the edge of the screen and into a second line."

    override suspend fun fetchHistoryFeed(limit: Long): Result<Reply.HistoryFeed> {
        delay(NETWORK_MS)
        return Result.success(
            Reply.HistoryFeed(
                nowMs = 0L,
                items = threads.filterKeys { it != RUNNING_THREAD }.map { (id, turns) ->
                    HistoryItem(
                        id = turns.last().id,
                        conversationId = id,
                        turnCount = turns.size.toLong(),
                        lane = Lane.THREAD,
                        status = TurnStatus.COMPLETED,
                        origin = TurnOrigin.TYPED,
                        createdAtMs = 0L,
                        createdLocal = "2026-01-01 12:00",
                        createdDate = "2026-01-01",
                        relativeTime = "2 hours ago",
                        title = turns.first().request,
                        requestPreview = turns.last().request,
                        answerPreview = "Here is a short answer.",
                        widgetCount = 0L,
                        hasAnswer = true,
                    )
                },
                activeThreads = listOf(
                    HistoryActiveThread(
                        id = RUNNING_THREAD + 1,
                        conversationId = RUNNING_THREAD,
                        lane = Lane.THREAD,
                        status = TurnStatus.RUNNING,
                        createdAtMs = 0L,
                        elapsedSecs = 75L,
                        title = "What is on today?",
                        request = "And tomorrow?",
                        origin = TurnOrigin.TYPED,
                        latestStatus = "Checking the calendar",
                    ),
                ),
            ),
        )
    }

    override suspend fun fetchConversation(
        conversationId: Long,
        before: Long?,
        limit: Long,
    ): Result<LoadedTurns> {
        delay(NETWORK_MS)
        val turns = threads[conversationId].orEmpty().filter { before == null || it.id < before }
        return Result.success(LoadedTurns(turns.takeLast(limit.toInt()), hasMore = turns.size > limit))
    }

    override suspend fun fetchTurn(turnId: Long): Result<TurnRecord?> =
        Result.success(threads.values.flatten().firstOrNull { it.id == turnId })

    override fun startAsk(text: String, source: InputSource, replyToTurnId: Long?, forceNew: Boolean) {
        val turnId = nextTurnId++
        val conversationId = threads.entries.firstOrNull { (_, turns) -> turns.any { it.id == replyToTurnId } }?.key
        answer(turnId, conversationId ?: turnId, text, ActiveTurnSnapshot(turnId = turnId, promptText = text))
    }

    override fun attachToConversation(conversationId: Long) = answer(
        turnId = RUNNING_THREAD + 1,
        conversationId = conversationId,
        prompt = "And tomorrow?",
        start = ActiveTurnSnapshot(
            turnId = RUNNING_THREAD + 1,
            conversationId = conversationId,
            promptText = "And tomorrow?",
            progressStatus = "Checking the calendar",
        ),
    )

    private fun answer(turnId: Long, conversationId: Long, prompt: String, start: ActiveTurnSnapshot) {
        answering?.cancel()
        activeTurn.value = start
        answering = scope.launch {
            val text = List(12) { "Paragraph ${it + 1}. ${answerTo(prompt)}" }.joinToString("\n\n")
            for (length in 0..text.length step 24) {
                activeTurn.value = start.copy(streamedMarkdown = text.take(length))
                delay(100)
            }
            threads.getOrPut(conversationId) { mutableListOf() }
                .add(turn(turnId, conversationId, prompt).copy(answer = text))
            activeTurn.value = start.copy(
                conversationId = conversationId,
                streamedMarkdown = text,
                isStreaming = false,
                isCompleted = true,
            )
        }
    }

    override suspend fun cancelTurn(turnId: Long): Result<Unit> {
        clearActiveTurn()
        return Result.success(Unit)
    }

    override fun clearActiveTurn() {
        answering?.cancel()
        activeTurn.value = null
    }

    private fun <T> unused(): Result<T> = Result.failure(IOException("The gallery has no server"))

    override suspend fun answerQuestion(conversationId: Long, answer: String): Result<Unit> = unused()
    override suspend fun fetchStatus(): Result<Reply.Status> = unused()
    override suspend fun enroll(dashboardUrl: String, apiUrl: String, token: String): Result<DeviceRecord> = unused()
    override suspend fun verifyConnection(): Result<DeviceRecord> = unused()
    override suspend fun renewCertificateIfNeeded(force: Boolean): Result<Unit> = unused()
    override suspend fun unenroll() = Unit
    override suspend fun setPreferredLanguageTag(tag: String) = Unit
    override suspend fun setRemoteControlEnabled(enabled: Boolean) = Unit
    override suspend fun setHapticsEnabled(enabled: Boolean) = Unit
    override suspend fun setHapticStyle(styleId: String) = Unit

    private const val NETWORK_MS = 300L
}
