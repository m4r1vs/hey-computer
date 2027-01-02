package io.github.m4r1vs.heycomputer.wire

import io.github.m4r1vs.heycomputer.widget.InputValue
import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class OpenApiContractTest {
    private val openApiRoot: JsonObject by lazy {
        val configured = System.getProperty("hc.openapi.path") ?: "../docs/openapi.json"
        val file = sequenceOf(
            File(configured),
            File("../$configured"),
            File("../../docs/openapi.json"),
        ).firstOrNull { it.isFile }
            ?: error("Could not locate docs/openapi.json (hc.openapi.path=$configured, cwd=${File(".").absolutePath})")
        Json.parseToJsonElement(file.readText()).jsonObject
    }

    private val schemas: JsonObject by lazy {
        openApiRoot["components"]!!.jsonObject["schemas"]!!.jsonObject
    }

    private val validator: OpenApiSchemaValidator by lazy {
        OpenApiSchemaValidator(openApiRoot)
    }

    @Test
    fun outboundEnrollmentRequestsMatchOpenApi() {
        val enrollMinimal = OutboundJson.encodeToJsonElement(
            EnrollRequest.serializer(),
            EnrollRequest(token = "hc_e_synthetic_token", csrPem = SAMPLE_CSR_PEM),
        )
        validator.assertValid(enrollMinimal, "EnrollRequest", "EnrollRequest minimal")
        assertFalse(
            "Empty platform must be omitted, never null",
            enrollMinimal.jsonObject.containsKey("platform"),
        )

        val enrollMaximal = OutboundJson.encodeToJsonElement(
            EnrollRequest.serializer(),
            EnrollRequest(
                token = "hc_e_synthetic_token",
                csrPem = SAMPLE_CSR_PEM,
                platform = "android",
            ),
        )
        validator.assertValid(enrollMaximal, "EnrollRequest", "EnrollRequest maximal")
        assertEquals("android", enrollMaximal.jsonObject["platform"]!!.jsonPrimitive.content)

        val renew = OutboundJson.encodeToJsonElement(
            CertRenewRequest.serializer(),
            CertRenewRequest(csrPem = SAMPLE_CSR_PEM),
        )
        validator.assertValid(renew, "CertRenewRequest", "CertRenewRequest")
        assertEquals(setOf("csr_pem"), renew.jsonObject.keys)
    }

    /** Every tree of the shared fixtures keeps to the schema and is in the decoded reply as sent. */
    @Test
    fun cardTreesMatchOpenApiAndAreKeptRaw() {
        val widgets = File(checkNotNull(System.getProperty("hc.fixtures.path")), "widgets")
        fun views(dir: String) = File(widgets, dir).listFiles { f -> f.extension == "json" }!!.map {
            it.name to Json.parseToJsonElement(it.readText()).jsonObject["view"]!!
        }
        fun decoded(view: JsonElement): Pair<JsonObject, WidgetSpec> {
            val reply = buildJsonObject {
                put("type", "answer")
                put("id", 1L)
                put("text", "Hi")
                put("denied", buildJsonArray { })
                put("suppressed", false)
                put(
                    "widgets",
                    buildJsonArray {
                        add(
                            buildJsonObject {
                                put("id", "w-1")
                                put("kind", "card")
                                put("title", "Status")
                                put("data", buildJsonObject { })
                                put("view", view)
                            },
                        )
                    },
                )
            }
            val answer = InboundJson.decodeFromJsonElement(Reply.serializer(), reply) as Reply.Answer
            assertEquals("Hi", answer.text)
            return reply to answer.widgets.single()
        }
        val known = views("expand") + views("authored")
        assertTrue(known.isNotEmpty())
        for ((name, view) in known) {
            val (reply, widget) = decoded(view)
            validator.assertValid(reply, "Reply", name)
            assertEquals(name, view, widget.view)
        }
        for ((name, view) in views("tolerant") + ("no tree" to JsonPrimitive("broken"))) {
            assertEquals(name, view, decoded(view).second.view)
        }
    }

    @Test
    fun widgetActionResultsMatchOpenApi() {
        val minimal = buildJsonObject {
            put("type", "widget_action_result")
            put("action_id", "press-0001")
            put("outcome", "done")
        }
        val maximal = Json.parseToJsonElement(
            """{"type":"widget_action_result","action_id":"press-0001","outcome":"refused","reason":"changed",
            "message":"Look again.","started_turn":12,"repeated":true,"widgets":[{"turn_id":11,"widget":
            {"id":"w-1","kind":"day_plan","title":"Plan","data":{},"rev":"9f2c0000aaaa1111"}}]}""",
        )
        for (reply in listOf(minimal, maximal)) validator.assertValid(reply, "Reply", "$reply")
        val done = InboundJson.decodeFromJsonElement(Reply.serializer(), minimal) as Reply.WidgetActionResult
        assertTrue(done.isDone)
        val refused = InboundJson.decodeFromJsonElement(Reply.serializer(), maximal) as Reply.WidgetActionResult
        assertFalse(refused.isDone)
        assertEquals("Look again.", refused.message)
        assertEquals(12L, refused.startedTurn)
        assertTrue(refused.repeated)
        assertEquals(11L, refused.widgets.single().turnId)
        assertEquals("9f2c0000aaaa1111", refused.widgets.single().widget.rev)
    }

    @Test
    fun aPictureOfACardIsReadAsTheDaemonSendsIt() {
        val replies = listOf(
            """{"type":"widget_picture","outcome":"sent","etag":"5d41","mime":"image/webp","data_base64":"c291cA=="}""",
            """{"type":"widget_picture","outcome":"unchanged","etag":"5d41"}""",
            """{"type":"widget_picture","outcome":"missing"}""",
        ).map { Json.parseToJsonElement(it) }
        val read = replies.map {
            validator.assertValid(it, "Reply", "$it")
            InboundJson.decodeFromJsonElement(Reply.serializer(), it) as Reply.WidgetPicture
        }
        assertEquals(listOf("sent", "unchanged", "missing"), read.map { it.outcome })
        assertEquals("c291cA==", read.first().dataBase64)
        assertEquals(replies, read.map { InboundJson.encodeToJsonElement(Reply.serializer(), it) })
    }

    @Test
    fun outboundRequestsAndWsClientFramesMatchOpenApi() {
        val askMinimal = Request.Ask(text = "ping")
        val askMinimalJson = OutboundJson.encodeToJsonElement(Request.serializer(), askMinimal)
        validator.assertValid(askMinimalJson, "Request", "Request.Ask minimal")
        assertEquals(setOf("type", "text"), askMinimalJson.jsonObject.keys)

        val askMaximal = Request.Ask(
            text = "Analyze attached note",
            wait = true,
            new = true,
            profile = "fast",
            attachments = listOf(
                Attachment(kind = AttachmentKind.FILE, name = "note.txt", text = "hello"),
                Attachment(
                    kind = AttachmentKind.IMAGE,
                    path = "/tmp/example.png",
                    name = "shot.png",
                    dataBase64 = "AAEC",
                ),
            ),
            source = InputSource.VOICE,
            replyTo = 42L,
            interrupt = true,
            stream = true,
            project = "demo-project",
            origin = OriginContext(
                deviceId = "dev-0123456789abcdef",
                host = "phone.example.com",
                platform = "android",
                location = "mobile",
                ambientContext = "screen=home",
            ),
        )
        val askMaximalJson = OutboundJson.encodeToJsonElement(Request.serializer(), askMaximal)
        validator.assertValid(askMaximalJson, "Request", "Request.Ask maximal")
        assertFalse(askMaximalJson.jsonObject["attachments"]!!.jsonArray[0].jsonObject.containsKey("path"))

        val originMinimal = Request.Ask(
            text = "hello",
            origin = OriginContext(platform = "android"),
        )
        val originMinimalJson = OutboundJson.encodeToJsonElement(Request.serializer(), originMinimal)
        validator.assertValid(originMinimalJson, "Request", "Request.Ask minimal origin")
        assertEquals(
            setOf("platform"),
            originMinimalJson.jsonObject["origin"]!!.jsonObject.keys,
        )

        val requests: List<Pair<String, Request>> = listOf(
            "Ask minimal" to askMinimal,
            "Ask maximal" to askMaximal,
            "Attach" to Request.Attach(conversationId = 7L),
            "AnswerQuestion" to Request.AnswerQuestion(conversationId = 7L, answer = "yes"),
            "Cancel minimal" to Request.Cancel(),
            "Cancel maximal" to Request.Cancel(id = 12L, keepCoding = true),
            "HistoryFeed minimal" to Request.HistoryFeed(),
            "HistoryFeed maximal" to Request.HistoryFeed(
                limit = 50L,
                lane = Lane.THREAD,
                noThreads = true,
                includeFailed = true,
                includeSuppressed = true,
                includeHidden = true,
                projectSlug = "demo",
                sinceMs = 1_700_000_000_000L,
                query = "deploy",
            ),
            "ConversationGet minimal" to Request.ConversationGet(id = 7L),
            "ConversationGet maximal" to Request.ConversationGet(
                id = 7L,
                includeLater = false,
                before = 40L,
                limit = 20L,
            ),
            "WidgetAction minimal" to
                Request.WidgetAction(99L, "day_plan", "9f2c0000aaaa1111", "confirm", emptyMap(), "press-0001"),
            "WidgetAction maximal" to Request.WidgetAction(
                turnId = 99L,
                widgetId = "day_plan",
                rev = "9f2c0000aaaa1111",
                control = "confirm",
                values = listOf(InputValue.Tick(true), InputValue.Level(3), InputValue.Text("later"))
                    .withIndex().associate { (i, value) -> "input.$i" to value.toJson() },
                actionId = "press-0001",
            ),
            "WidgetPicture minimal" to Request.WidgetPicture(99L, "recipe", "9f2c0000aaaa1111"),
            "WidgetPicture maximal" to Request.WidgetPicture(99L, "recipe", "9f2c0000aaaa1111", etag = "5d41402abc4b2a76"),
            "TurnGet" to Request.TurnGet(id = 99L),
            "TurnSeen" to Request.TurnSeen(id = 99L),
            "Status" to Request.Status,
        )

        for ((label, req) in requests) {
            val encoded = OutboundJson.encodeToJsonElement(Request.serializer(), req)
            validator.assertValid(encoded, "Request", label)
            val wrapped = OutboundJson.encodeToJsonElement(
                WsClientFrame.serializer(),
                WsClientFrame.RequestFrame(reqId = "req-1", request = req),
            )
            validator.assertValid(wrapped, "WsClientFrame", "WsClientFrame.RequestFrame($label)")
        }

        val cancelFrame = OutboundJson.encodeToJsonElement(
            WsClientFrame.serializer(),
            WsClientFrame.CancelRequest(reqId = "req-1"),
        )
        validator.assertValid(cancelFrame, "WsClientFrame", "WsClientFrame.CancelRequest")

        val pingMinimal = OutboundJson.encodeToJsonElement(
            WsClientFrame.serializer(),
            WsClientFrame.Ping(),
        )
        validator.assertValid(pingMinimal, "WsClientFrame", "WsClientFrame.Ping minimal")
        assertEquals(setOf("op"), pingMinimal.jsonObject.keys)

        val pingMaximal = OutboundJson.encodeToJsonElement(
            WsClientFrame.serializer(),
            WsClientFrame.Ping(tsMs = 1_700_000_000_123L),
        )
        validator.assertValid(pingMaximal, "WsClientFrame", "WsClientFrame.Ping maximal")

        val presenceMinimal = OutboundJson.encodeToJsonElement(
            WsClientFrame.serializer(),
            WsClientFrame.NodePresenceFrame(presence = NodePresence()),
        )
        validator.assertValid(presenceMinimal, "WsClientFrame", "WsClientFrame.NodePresenceFrame minimal")

        val presenceMaximal = OutboundJson.encodeToJsonElement(
            WsClientFrame.serializer(),
            WsClientFrame.NodePresenceFrame(
                presence = NodePresence(
                    locked = true,
                    locationTag = "home",
                    idleSecs = 15L,
                    activeWindowHint = "com.example.clock",
                    capabilities = NodeCapabilities(
                        clipboardCopy = true,
                        openUrl = true,
                        phoneClock = true,
                        phoneDevice = true,
                        phoneNotifications = true,
                        phoneUi = true,
                        phoneNotify = true,
                    ),
                ),
            ),
        )
        validator.assertValid(presenceMaximal, "WsClientFrame", "WsClientFrame.NodePresenceFrame maximal")
        assertEquals(
            "true",
            presenceMaximal.jsonObject["presence"]!!.jsonObject["capabilities"]!!
                .jsonObject["phone_notify"]!!.jsonPrimitive.content,
        )

        val rpcResults: List<Pair<String, NodeRpcResult>> = listOf(
            "Ok" to NodeRpcResult.Ok,
            "PhoneJson" to NodeRpcResult.PhoneJson(
                data = buildJsonObject {
                    put("action", "set_timer")
                    put("length_seconds", 300)
                },
            ),
            "PhoneScreenshot minimal" to NodeRpcResult.PhoneScreenshot(
                mimeType = "image/jpeg",
                dataBase64 = "AAEC",
                width = 1080,
                height = 2340,
            ),
            "PhoneScreenshot maximal" to NodeRpcResult.PhoneScreenshot(
                mimeType = "image/jpeg",
                dataBase64 = "AAEC",
                width = 1080,
                height = 2340,
                screenWidth = 1440,
                screenHeight = 3120,
                packageName = "com.example.app",
            ),
            "Error" to NodeRpcResult.Error(
                code = NodeErrorCode.UNAUTHORIZED_LANE,
                message = "SEC-4 denied",
            ),
        )
        for ((label, rpcResult) in rpcResults) {
            val encodedResult = OutboundJson.encodeToJsonElement(NodeRpcResult.serializer(), rpcResult)
            validator.assertValid(encodedResult, "NodeRpcResult", "NodeRpcResult($label)")
            val wrappedResult = OutboundJson.encodeToJsonElement(
                WsClientFrame.serializer(),
                WsClientFrame.NodeRpcResponseFrame(rpcId = "rpc-1", result = rpcResult),
            )
            validator.assertValid(wrappedResult, "WsClientFrame", "WsClientFrame.NodeRpcResponseFrame($label)")
        }
    }

    @Test
    fun inboundEnrollmentAndDeviceRecordMatchOpenApiAndDecode() {
        val enrollResponseJson = buildJsonObject {
            put("device_id", "dev-0123456789abcdef")
            put("cert_pem", SAMPLE_CERT_PEM)
            put("ca_cert_pem", SAMPLE_CA_PEM)
            put("ca_fingerprint", "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
            put("expires_at_ms", 1_800_000_000_000L)
        }
        validator.assertValid(enrollResponseJson, "EnrollResponse", "EnrollResponse minimal")
        val enrollResponse = InboundJson.decodeFromJsonElement(
            EnrollResponse.serializer(),
            enrollResponseJson,
        )
        assertEquals("dev-0123456789abcdef", enrollResponse.deviceId)
        assertEquals(1_800_000_000_000L, enrollResponse.expiresAtMs)

        val enrollResponseWithFuture = withFutureUnknown(enrollResponseJson)
        val decodedFutureEnroll = InboundJson.decodeFromJsonElement(
            EnrollResponse.serializer(),
            enrollResponseWithFuture,
        )
        assertEquals(enrollResponse, decodedFutureEnroll)

        val deviceMinimalJson = buildJsonObject {
            put("id", "dev-0123456789abcdef")
            put("name", "Example Phone")
            put("role", "mobile")
            put("online", true)
            put("locked", false)
            put("created_at", 1_700_000_000_000L)
        }
        validator.assertValid(deviceMinimalJson, "DeviceRecord", "DeviceRecord minimal")
        val deviceMinimal = InboundJson.decodeFromJsonElement(
            DeviceRecord.serializer(),
            deviceMinimalJson,
        )
        assertEquals(DeviceRole.MOBILE, deviceMinimal.role)
        assertEquals("", deviceMinimal.platform)
        assertTrue(deviceMinimal.capabilities.isEmpty())
        assertNull(deviceMinimal.revokedAt)

        val deviceMaximalJson = buildJsonObject {
            put("id", "dev-0123456789abcdef")
            put("name", "Example Phone")
            put("role", "mobile")
            put("platform", "android")
            put("cert_serial", "0a1b2c")
            put("cert_fingerprint", "abcdef")
            put("capabilities", buildJsonArray { add(JsonPrimitive("tts")) })
            put("online", true)
            put("locked", false)
            put("location_tag", "home")
            put("last_seen_at", 1_700_000_010_000L)
            put("created_at", 1_700_000_000_000L)
            put("revoked_at", JsonNull)
        }
        validator.assertValid(deviceMaximalJson, "DeviceRecord", "DeviceRecord maximal")
        val decodedMaximal = InboundJson.decodeFromJsonElement(
            DeviceRecord.serializer(),
            withFutureUnknown(deviceMaximalJson),
        )
        assertEquals("android", decodedMaximal.platform)
        assertEquals(listOf("tts"), decodedMaximal.capabilities)
    }

    @Test
    fun inboundRepliesMatchOpenApiAndDecodeMinimalAndMaximal() {
        val sampleQuestion = buildJsonObject {
            put("question", "Continue deployment?")
            put("kind", "yes_no")
            put("asked_at_ms", 1_700_000_000_100L)
        }
        val sampleStatusNote = buildJsonObject {
            put("at_ms", 1_700_000_000_050L)
            put("kind", "narration")
            put("text", "Checking service health")
            put("answer", "ok")
        }
        val sampleInbox = buildJsonObject {
            put("at_ms", 1_700_000_000_200L)
            put("from", "user")
            put("text", "Also check logs")
        }
        val sampleWidget = buildJsonObject {
            put("id", "w-1")
            put("kind", "card")
            put("title", "Status")
            put("data", buildJsonObject { put("ok", true) })
        }
        val sampleTurnMinimal = buildJsonObject {
            put("id", 10L)
            put("lane", "thread")
            put("status", "completed")
            put("conversation_id", 7L)
            put("created_at_ms", 1_700_000_000_000L)
            put("request", "Hi")
            put("answer", "Hello!")
        }
        val sampleTurnMaximal = buildJsonObject {
            put("id", 11L)
            put("lane", "thread")
            put("status", "completed")
            put("profile", "fast")
            put("session_id", "sess-1")
            put("conversation_id", 7L)
            put("created_at_ms", 1_700_000_000_000L)
            put("started_at_ms", 1_700_000_000_100L)
            put("finished_at_ms", 1_700_000_001_000L)
            put("request", "Hi")
            put("answer", "**Hello**")
            put("denied", buildJsonArray { add(JsonPrimitive("rm")) })
            put(
                "attachments",
                buildJsonArray {
                    add(
                        buildJsonObject {
                            put("kind", "file")
                            put("name", "a.txt")
                            put("mime_type", "text/plain")
                            put("bytes", 12L)
                        },
                    )
                },
            )
            put("fail_reason", JsonNull)
            put("error_message", JsonNull)
            put("suppressed_token", JsonNull)
            put("widgets", buildJsonArray { add(sampleWidget) })
            put("origin", "voice")
            put("schedule_id", 3L)
            put("hidden", false)
            put("caller", "agy")
            put("project_slug", "demo")
            put("status_notes", buildJsonArray { add(sampleStatusNote) })
            put("pending_question", sampleQuestion)
            put("tool_icons", buildJsonArray { add(JsonPrimitive("tool")) })
            put("thread_hop", 1)
            put("origin_device_id", "dev-1")
            put("origin_host", "phone.example.com")
            put("origin_platform", "android")
            put("origin_location", "mobile")
            put("started_by_action", "confirm")
        }
        val sampleHistoryItemMinimal = buildJsonObject {
            put("id", 10L)
            put("conversation_id", 7L)
            put("turn_count", 2L)
            put("lane", "thread")
            put("status", "completed")
            put("origin", "typed")
            put("created_at_ms", 1_700_000_000_000L)
            put("created_local", "12:00")
            put("created_date", "2026-12-21")
            put("relative_time", "2m ago")
            put("title", "Demo thread")
            put("request_preview", "Check status")
            put("answer_preview", "All good")
            put("widget_count", 0L)
            put("has_answer", true)
        }
        val sampleHistoryActiveMinimal = buildJsonObject {
            put("id", 12L)
            put("conversation_id", 8L)
            put("lane", "thread")
            put("status", "running")
            put("created_at_ms", 1_700_000_000_000L)
            put("elapsed_secs", 5L)
            put("title", "Active thread")
            put("request", "Working")
            put("origin", "voice")
        }
        val sampleActiveSummaryMaximal = buildJsonObject {
            put("conversation_id", 8L)
            put("turn_id", 12L)
            put("status", "needs_attention")
            put("profile", "deep")
            put("project_slug", "demo")
            put("title", "Active thread")
            put("latest_status", "waiting")
            put("pending_question", sampleQuestion)
            put("elapsed_secs", 12.5)
            put("queued_followups", 2L)
        }

        val replyFixtures: List<Pair<String, JsonObject>> = listOf(
            "accepted" to buildJsonObject {
                put("type", "accepted")
                put("id", 1L)
            },
            "progress" to buildJsonObject {
                put("type", "progress")
                put("id", 1L)
                put("status", "Thinking")
            },
            // Not in the model: the app shows the status and leaves out the rest.
            "progress taken" to buildJsonObject {
                put("type", "progress")
                put("id", 61L)
                put("status", "Added to the running answer")
                put(
                    "taken",
                    buildJsonObject {
                        put("turn_id", 58L)
                        put("as", "absorbed")
                    },
                )
            },
            "chunk" to buildJsonObject {
                put("type", "chunk")
                put("id", 1L)
                put("text", "Hello ")
            },
            "widget" to buildJsonObject {
                put("type", "widget")
                put("id", 1L)
                put("widget", sampleWidget)
            },
            "status_note" to buildJsonObject {
                put("type", "status_note")
                put("id", 1L)
                put("note", sampleStatusNote)
            },
            "question" to buildJsonObject {
                put("type", "question")
                put("id", 1L)
                put("conversation_id", 7L)
                put("question", sampleQuestion)
            },
            "question_cleared" to buildJsonObject {
                put("type", "question_cleared")
                put("id", 1L)
                put("conversation_id", 7L)
                put("answer", "yes")
            },
            "inbox_queued" to buildJsonObject {
                put("type", "inbox_queued")
                put("conversation_id", 7L)
                put("message", sampleInbox)
            },
            "inbox_removed" to buildJsonObject {
                put("type", "inbox_removed")
                put("conversation_id", 7L)
                put("turn_id", 15L)
                put("taken_in", true)
            },
            "reset" to buildJsonObject {
                put("type", "reset")
                put("id", 1L)
            },
            "answer minimal" to buildJsonObject {
                put("type", "answer")
                put("id", 1L)
                put("text", "Done.")
            },
            "answer maximal" to buildJsonObject {
                put("type", "answer")
                put("id", 1L)
                put("text", "Done.")
                put("denied", buildJsonArray { add(JsonPrimitive("curl")) })
                put("suppressed", false)
                put("widgets", buildJsonArray { add(sampleWidget) })
                put("conversation_id", 7L)
                put("profile", "fast")
                put("tool_icons", buildJsonArray { add(JsonPrimitive("search")) })
                put("project_slug", "demo")
                put("status_notes", buildJsonArray { add(sampleStatusNote) })
            },
            "failed" to buildJsonObject {
                put("type", "failed")
                put("id", 1L)
                put("reason", "network_error")
                put("message", "Temporary DNS failure")
            },
            "thread_snapshot minimal" to buildJsonObject {
                put("type", "thread_snapshot")
                put("conversation_id", 7L)
                put("turn_id", 10L)
                put("status", "running")
                put("request", "Hi")
                put("text_so_far", "Part")
            },
            "thread_snapshot maximal" to buildJsonObject {
                put("type", "thread_snapshot")
                put("conversation_id", 7L)
                put("turn_id", 10L)
                put("status", "needs_attention")
                put("request", "Hi")
                put("text_so_far", "Part")
                put("profile", "deep")
                put("project_slug", "demo")
                put("progress", "waiting")
                put("status_notes", buildJsonArray { add(sampleStatusNote) })
                put("widgets", buildJsonArray { add(sampleWidget) })
                put("pending_question", sampleQuestion)
                put("queued_messages", buildJsonArray { add(sampleInbox) })
            },
            "history_feed" to buildJsonObject {
                put("type", "history_feed")
                put("now_ms", 1_700_000_005_000L)
                put("items", buildJsonArray { add(sampleHistoryItemMinimal) })
                put("active_threads", buildJsonArray { add(sampleHistoryActiveMinimal) })
            },
            "conversation minimal" to buildJsonObject {
                put("type", "conversation")
                put("turns", buildJsonArray { add(sampleTurnMinimal) })
                put("has_more", false)
            },
            "conversation maximal" to buildJsonObject {
                put("type", "conversation")
                put("turns", buildJsonArray { add(sampleTurnMaximal) })
                put("has_more", true)
            },
            "turn null" to buildJsonObject {
                put("type", "turn")
                put("turn", JsonNull)
            },
            "turn present" to buildJsonObject {
                put("type", "turn")
                put("turn", sampleTurnMaximal)
            },
            "status minimal" to buildJsonObject {
                put("type", "status")
                put("agent", "ready")
                put("queued_threads", 0L)
                put("needs_attention_count", 0L)
                put("handled", 5L)
            },
            "status maximal" to buildJsonObject {
                put("type", "status")
                put("agent", "ready")
                put("active_threads", buildJsonArray { add(sampleActiveSummaryMaximal) })
                put("queued_threads", 1L)
                put("needs_attention_count", 1L)
                put("handled", 42L)
                put("speak", true)
                put("speaking", true)
                put("speaking_turn_id", 12L)
                put("running_schedules", buildJsonArray { add(JsonPrimitive(4L)) })
                put(
                    "mcp_oauth_warnings",
                    buildJsonArray {
                        add(
                            buildJsonObject {
                                put("server", "calendar")
                                put("kind", "token_expired")
                                put("detail", "Access token expired")
                            },
                        )
                    },
                )
            },
            "ok" to buildJsonObject {
                put("type", "ok")
                put("message", "saved")
            },
            "cancelled null" to buildJsonObject {
                put("type", "cancelled")
                put("id", JsonNull)
            },
            "cancelled id" to buildJsonObject {
                put("type", "cancelled")
                put("id", 7L)
            },
            "error" to buildJsonObject {
                put("type", "error")
                put("message", "bad request")
            },
        )

        for ((label, jsonObj) in replyFixtures) {
            validator.assertValid(jsonObj, "Reply", "Reply($label)")
            val decoded = InboundJson.decodeFromJsonElement(Reply.serializer(), jsonObj)
            assertTrue("Expected known Reply for $label, got $decoded", decoded !is Reply.Unknown)

            val decodedWithFuture = InboundJson.decodeFromJsonElement(
                Reply.serializer(),
                withFutureUnknown(jsonObj),
            )
            assertEquals("Unknown fields must be ignored for $label", decoded, decodedWithFuture)
        }

        // Verify null fields explicitly decoded as null.
        val turnNull = InboundJson.decodeFromJsonElement(
            Reply.serializer(),
            buildJsonObject {
                put("type", "turn")
                put("turn", JsonNull)
            },
        ) as Reply.Turn
        assertNull(turnNull.turn)

        val cancelledNull = InboundJson.decodeFromJsonElement(
            Reply.serializer(),
            buildJsonObject {
                put("type", "cancelled")
                put("id", JsonNull)
            },
        ) as Reply.Cancelled
        assertNull(cancelledNull.id)

        // Verify flat Status decoding works and captures fields directly.
        val flatStatus = InboundJson.decodeFromString(
            Reply.serializer(),
            """{"type":"status","agent":"ready","queued_threads":0,"needs_attention_count":0,"handled":5}""",
        ) as Reply.Status
        assertEquals(AgentState.READY, flatStatus.agent)
        assertEquals(5L, flatStatus.handled)

        // Verify TurnRecord defaults when origin and thread_hop are omitted.
        val decodedTurnMinimal = InboundJson.decodeFromJsonElement(
            TurnRecord.serializer(),
            sampleTurnMinimal,
        )
        assertEquals(TurnOrigin.CLI, decodedTurnMinimal.origin)
        assertEquals(0, decodedTurnMinimal.threadHop)
    }

    @Test
    fun inboundWsServerFramesMatchOpenApiAndDecode() {
        val frames: List<Pair<String, JsonObject>> = listOf(
            "hello minimal" to buildJsonObject {
                put("op", "hello")
                put("protocol_version", 2L)
            },
            "hello maximal" to buildJsonObject {
                put("op", "hello")
                put("protocol_version", 2L)
                put("device_id", "dev-0123456789abcdef")
                put("role", "mobile")
            },
            "reply" to buildJsonObject {
                put("op", "reply")
                put("req_id", "req-1")
                put(
                    "reply",
                    buildJsonObject {
                        put("type", "accepted")
                        put("id", 77L)
                    },
                )
            },
            "done" to buildJsonObject {
                put("op", "done")
                put("req_id", "req-1")
            },
            "pong minimal" to buildJsonObject {
                put("op", "pong")
            },
            "pong maximal" to buildJsonObject {
                put("op", "pong")
                put("ts_ms", 1_700_000_000_555L)
            },
            "error without req_id" to buildJsonObject {
                put("op", "error")
                put("message", "parse error")
            },
            "error with req_id" to buildJsonObject {
                put("op", "error")
                put("req_id", "req-1")
                put("message", "unauthorized")
            },
            "node_rpc_request phone_clock set_alarm" to buildJsonObject {
                put("op", "node_rpc_request")
                put("rpc_id", "rpc-clock-1")
                put(
                    "rpc",
                    buildJsonObject {
                        put("kind", "phone_clock")
                        put(
                            "action",
                            buildJsonObject {
                                put("op", "set_alarm")
                                put("hour", 7)
                                put("minute", 30)
                                put("message", "Wake up")
                                put("days", buildJsonArray { add(JsonPrimitive("mon")); add(JsonPrimitive("fri")) })
                                put("vibrate", true)
                                put("skip_ui", true)
                            },
                        )
                        put(
                            "auth",
                            buildJsonObject {
                                put("turn_id", 10L)
                                put("conversation_id", 2L)
                                put("actor", "human")
                                put("lane", "thread")
                            },
                        )
                    },
                )
            },
            "node_rpc_request phone_clock stopwatch" to buildJsonObject {
                put("op", "node_rpc_request")
                put("rpc_id", "rpc-clock-2")
                put(
                    "rpc",
                    buildJsonObject {
                        put("kind", "phone_clock")
                        put(
                            "action",
                            buildJsonObject {
                                put("op", "stopwatch")
                                put("command", "start")
                            },
                        )
                        put(
                            "auth",
                            buildJsonObject {
                                put("turn_id", 11L)
                                put("conversation_id", 2L)
                                put("actor", "human")
                                put("lane", "thread")
                            },
                        )
                    },
                )
            },
            "node_rpc_request phone_device open_intent" to buildJsonObject {
                put("op", "node_rpc_request")
                put("rpc_id", "rpc-dev-1")
                put(
                    "rpc",
                    buildJsonObject {
                        put("kind", "phone_device")
                        put(
                            "action",
                            buildJsonObject {
                                put("op", "open_intent")
                                put("action", "view")
                                put("uri", "https://example.com")
                                put("extras", buildJsonObject { put("k", "v") })
                            },
                        )
                        put(
                            "auth",
                            buildJsonObject {
                                put("turn_id", 12L)
                                put("conversation_id", 2L)
                                put("actor", "human")
                                put("lane", "thread")
                            },
                        )
                    },
                )
            },
            "node_rpc_request phone_notifications reply" to buildJsonObject {
                put("op", "node_rpc_request")
                put("rpc_id", "rpc-notif-1")
                put(
                    "rpc",
                    buildJsonObject {
                        put("kind", "phone_notifications")
                        put(
                            "action",
                            buildJsonObject {
                                put("op", "reply")
                                put("key", "notif-key-1")
                                put("text", "On my way")
                            },
                        )
                        put(
                            "auth",
                            buildJsonObject {
                                put("turn_id", 13L)
                                put("conversation_id", 2L)
                                put("actor", "human")
                                put("lane", "thread")
                            },
                        )
                    },
                )
            },
            "node_rpc_request phone_ui global_action" to buildJsonObject {
                put("op", "node_rpc_request")
                put("rpc_id", "rpc-ui-1")
                put(
                    "rpc",
                    buildJsonObject {
                        put("kind", "phone_ui")
                        put(
                            "action",
                            buildJsonObject {
                                put("op", "global_action")
                                put("action", "home")
                            },
                        )
                        put(
                            "auth",
                            buildJsonObject {
                                put("turn_id", 14L)
                                put("conversation_id", 2L)
                                put("actor", "human")
                                put("lane", "thread")
                            },
                        )
                    },
                )
            },
            "node_rpc_request clipboard_copy" to buildJsonObject {
                put("op", "node_rpc_request")
                put("rpc_id", "rpc-clip-1")
                put(
                    "rpc",
                    buildJsonObject {
                        put("kind", "clipboard_copy")
                        put("text", "copied text")
                    },
                )
            },
            "node_rpc_request open_url" to buildJsonObject {
                put("op", "node_rpc_request")
                put("rpc_id", "rpc-url-1")
                put(
                    "rpc",
                    buildJsonObject {
                        put("kind", "open_url")
                        put("url", "https://example.com")
                    },
                )
            },
            "push_event present minimal" to buildJsonObject {
                put("op", "push_event")
                put(
                    "event",
                    buildJsonObject {
                        put("kind", "present")
                        put("event_id", "evt-1")
                        put(
                            "item",
                            buildJsonObject {
                                put("title", "Morning Brief")
                                put("body", "3 items today")
                                put("urgency", "normal")
                                put("kind", "notification")
                                put("speak", false)
                            },
                        )
                    },
                )
            },
            "push_event present maximal" to buildJsonObject {
                put("op", "push_event")
                put(
                    "event",
                    buildJsonObject {
                        put("kind", "present")
                        put("event_id", "evt-2")
                        put("conversation_id", 42L)
                        put("turn_id", 99L)
                        put(
                            "item",
                            buildJsonObject {
                                put("title", "Question")
                                put("body", "Deploy now?")
                                put("urgency", "low")
                                put("conversation_id", 42L)
                                put("turn_id", 99L)
                                put("kind", "question")
                                put("speak", true)
                            },
                        )
                    },
                )
            },
            "push_event dismiss minimal" to buildJsonObject {
                put("op", "push_event")
                put(
                    "event",
                    buildJsonObject {
                        put("kind", "dismiss")
                        put("conversation_id", 42L)
                        put("reason", "")
                    },
                )
            },
            "push_event dismiss maximal" to buildJsonObject {
                put("op", "push_event")
                put(
                    "event",
                    buildJsonObject {
                        put("kind", "dismiss")
                        put("conversation_id", 42L)
                        put("turn_id", 99L)
                        put("reason", "viewed_on_desktop")
                    },
                )
            },
        )

        for ((label, jsonObj) in frames) {
            validator.assertValid(jsonObj, "WsServerFrame", "WsServerFrame($label)")
            val decoded = InboundJson.decodeFromJsonElement(WsServerFrame.serializer(), jsonObj)
            assertTrue("Expected known WsServerFrame for $label, got $decoded", decoded !is WsServerFrame.Unknown)

            val decodedWithFuture = InboundJson.decodeFromJsonElement(
                WsServerFrame.serializer(),
                withFutureUnknown(jsonObj),
            )
            assertEquals("Unknown fields must be ignored for $label", decoded, decodedWithFuture)
        }
    }

    @Test
    fun unknownReplyAndWsServerFrameFallbackToUnknown() {
        val unknownReplyJson = buildJsonObject {
            put("type", "future_reply_v99")
            put("payload", buildJsonObject { put("x", 1) })
        }
        val unknownReply = InboundJson.decodeFromJsonElement(Reply.serializer(), unknownReplyJson)
        assertTrue(unknownReply is Reply.Unknown)
        unknownReply as Reply.Unknown
        assertEquals("future_reply_v99", unknownReply.type)
        assertEquals(unknownReplyJson, unknownReply.raw)

        val unknownFrameJson = buildJsonObject {
            put("op", "future_op_v99")
            put("data", "hello")
        }
        val unknownFrame = InboundJson.decodeFromJsonElement(WsServerFrame.serializer(), unknownFrameJson)
        assertTrue(unknownFrame is WsServerFrame.Unknown)
        unknownFrame as WsServerFrame.Unknown
        assertEquals("future_op_v99", unknownFrame.op)
        assertEquals(unknownFrameJson, unknownFrame.raw)

        val unknownRpcFrameJson = buildJsonObject {
            put("op", "node_rpc_request")
            put("rpc_id", "rpc-unknown")
            put(
                "rpc",
                buildJsonObject {
                    put("kind", "future_rpc_v99")
                    put("x", 1)
                },
            )
        }
        val unknownRpcFrame = InboundJson.decodeFromJsonElement(
            WsServerFrame.serializer(),
            unknownRpcFrameJson,
        ) as WsServerFrame.NodeRpcRequestFrame
        assertTrue(unknownRpcFrame.rpc is NodeRpc.Unknown)
        assertEquals("future_rpc_v99", (unknownRpcFrame.rpc as NodeRpc.Unknown).kind)

        val draftDismissFrameJson = buildJsonObject {
            put("op", "push_event")
            put(
                "event",
                buildJsonObject {
                    put("kind", "draft_dismiss")
                    put("id", 7L)
                    put("token", "tok-1")
                },
            )
        }
        validator.assertValid(draftDismissFrameJson, "WsServerFrame", "WsServerFrame(push_event draft_dismiss)")
        val draftDismissFrame = InboundJson.decodeFromJsonElement(
            WsServerFrame.serializer(),
            draftDismissFrameJson,
        ) as WsServerFrame.PushEventFrame
        assertTrue(draftDismissFrame.event is PushEvent.Unknown)
        assertEquals("draft_dismiss", (draftDismissFrame.event as PushEvent.Unknown).kind)

        val notifyAckFrameJson = buildJsonObject {
            put("op", "push_event")
            put(
                "event",
                buildJsonObject {
                    put("kind", "notify_ack")
                    put("event_id", "evt-ack")
                },
            )
        }
        validator.assertValid(notifyAckFrameJson, "WsServerFrame", "WsServerFrame(push_event notify_ack)")
        val notifyAckFrame = InboundJson.decodeFromJsonElement(
            WsServerFrame.serializer(),
            notifyAckFrameJson,
        ) as WsServerFrame.PushEventFrame
        assertTrue(notifyAckFrame.event is PushEvent.Unknown)
        assertEquals("notify_ack", (notifyAckFrame.event as PushEvent.Unknown).kind)

        val futurePushEventJson = buildJsonObject {
            put("kind", "future_push_v99")
            put("payload", 123)
        }
        val futurePushEvent = InboundJson.decodeFromJsonElement(PushEvent.serializer(), futurePushEventJson)
        assertTrue(futurePushEvent is PushEvent.Unknown)
        futurePushEvent as PushEvent.Unknown
        assertEquals("future_push_v99", futurePushEvent.kind)
        assertEquals(futurePushEventJson, futurePushEvent.raw)

        // Verify serde(default) fields can be omitted during inbound decoding.
        val omittedReasonDismiss = InboundJson.decodeFromJsonElement(
            PushEvent.serializer(),
            buildJsonObject {
                put("kind", "dismiss")
                put("conversation_id", 42L)
            },
        ) as PushEvent.Dismiss
        assertEquals("", omittedReasonDismiss.reason)
        assertNull(omittedReasonDismiss.turnId)
    }

    @Test
    fun allPhoneActionVariantsMatchOpenApi() {
        val sampleAuth = NodeExecAuth(
            turnId = 42L,
            conversationId = 7L,
            actor = Actor.HUMAN,
            lane = Lane.THREAD,
        )

        val clockActions = listOf(
            "set_alarm" to PhoneClockAction.SetAlarm(
                hour = 6,
                minute = 45,
                message = "Gym",
                days = listOf(Weekday.MON, Weekday.WED, Weekday.FRI),
                vibrate = true,
                skipUi = true,
            ),
            "dismiss_alarm" to PhoneClockAction.DismissAlarm(
                searchMode = "next",
                message = "Gym",
                hour = 6,
                minute = 45,
            ),
            "snooze_alarm" to PhoneClockAction.SnoozeAlarm,
            "show_alarms" to PhoneClockAction.ShowAlarms,
            "set_timer" to PhoneClockAction.SetTimer(
                lengthSeconds = 300,
                message = "Tea",
                skipUi = true,
            ),
            "dismiss_timer" to PhoneClockAction.DismissTimer,
            "show_timers" to PhoneClockAction.ShowTimers,
            "stopwatch" to PhoneClockAction.Stopwatch(command = StopwatchCommand.STATUS),
        )
        for ((label, action) in clockActions) {
            val encoded = OutboundJson.encodeToJsonElement(PhoneClockAction.serializer(), action)
            validator.assertValid(encoded, "PhoneClockAction", label)
            val rpcJson = OutboundJson.encodeToJsonElement(
                NodeRpc.serializer(),
                NodeRpc.PhoneClock(action = action, auth = sampleAuth),
            )
            validator.assertValid(rpcJson, "NodeRpc", "NodeRpc.PhoneClock($label)")
        }

        val deviceActions = listOf(
            "get_state" to PhoneDeviceAction.GetState,
            "set_volume" to PhoneDeviceAction.SetVolume(
                stream = AudioStream.MEDIA,
                levelPercent = 60,
                deltaSteps = -1,
                mute = false,
            ),
            "set_ringer_mode" to PhoneDeviceAction.SetRingerMode(mode = RingerMode.VIBRATE),
            "media_control" to PhoneDeviceAction.MediaControl(command = MediaCommand.TOGGLE),
            "set_dnd" to PhoneDeviceAction.SetDnd(mode = DndMode.PRIORITY),
            "set_flashlight" to PhoneDeviceAction.SetFlashlight(enabled = true),
            "set_brightness" to PhoneDeviceAction.SetBrightness(levelPercent = 50, auto = false),
            "set_screen_timeout" to PhoneDeviceAction.SetScreenTimeout(seconds = 60),
            "list_apps" to PhoneDeviceAction.ListApps(query = "clock", limit = 20),
            "launch_app" to PhoneDeviceAction.LaunchApp(
                packageName = "com.example.clock",
                appName = "Clock",
            ),
            "open_intent" to PhoneDeviceAction.OpenIntent(
                action = "view",
                uri = "https://example.com",
                packageName = "com.example.browser",
                mimeType = "text/html",
                extras = mapOf("source" to "test"),
            ),
        )
        for ((label, action) in deviceActions) {
            val encoded = OutboundJson.encodeToJsonElement(PhoneDeviceAction.serializer(), action)
            validator.assertValid(encoded, "PhoneDeviceAction", label)
            val rpcJson = OutboundJson.encodeToJsonElement(
                NodeRpc.serializer(),
                NodeRpc.PhoneDevice(action = action, auth = sampleAuth),
            )
            validator.assertValid(rpcJson, "NodeRpc", "NodeRpc.PhoneDevice($label)")
        }

        val notificationActions = listOf(
            "list" to PhoneNotificationAction.ListNotifications(packageName = "com.example.msg", limit = 10),
            "dismiss" to PhoneNotificationAction.Dismiss(key = "k-1"),
            "dismiss_all" to PhoneNotificationAction.DismissAll,
            "reply" to PhoneNotificationAction.Reply(key = "k-1", text = "ok"),
            "invoke_action" to PhoneNotificationAction.InvokeAction(key = "k-1", actionIndex = 0),
        )
        for ((label, action) in notificationActions) {
            val encoded = OutboundJson.encodeToJsonElement(PhoneNotificationAction.serializer(), action)
            validator.assertValid(encoded, "PhoneNotificationAction", label)
            val rpcJson = OutboundJson.encodeToJsonElement(
                NodeRpc.serializer(),
                NodeRpc.PhoneNotifications(action = action, auth = sampleAuth),
            )
            validator.assertValid(rpcJson, "NodeRpc", "NodeRpc.PhoneNotifications($label)")
        }

        val uiActions = listOf(
            "capture_tree" to PhoneUiAction.CaptureTree(maxNodes = 120, includeNonInteractive = true),
            "click_node" to PhoneUiAction.ClickNode(index = 3, longClick = true, returnTree = true, settleMs = 150),
            "tap_node" to PhoneUiAction.TapNode(index = 5, longClick = false, count = 2, returnTree = true, settleMs = 200),
            "set_text" to PhoneUiAction.SetText(index = 4, text = "hello", submit = true, returnTree = true),
            "scroll_node" to PhoneUiAction.ScrollNode(index = 2, direction = ScrollDirection.DOWN, returnTree = true),
            "tap" to PhoneUiAction.Tap(x = 100, y = 200, durationMs = 50, count = 2, returnTree = true),
            "swipe" to PhoneUiAction.Swipe(
                startX = 100,
                startY = 500,
                endX = 100,
                endY = 100,
                durationMs = 300,
                returnTree = true,
            ),
            "gesture_path drag_and_drop" to PhoneUiAction.GesturePath(
                strokes = listOf(
                    GestureStroke(
                        points = listOf(GesturePoint(300, 1400), GesturePoint(300, 600)),
                        durationMs = 400,
                        holdStartMs = 600,
                        holdEndMs = 200,
                        smooth = false,
                    ),
                ),
                returnTree = true,
                settleMs = 150,
            ),
            "gesture_path multi_stroke_smooth" to PhoneUiAction.GesturePath(
                strokes = listOf(
                    GestureStroke(
                        points = listOf(
                            GesturePoint(540, 1000),
                            GesturePoint(620, 1080),
                            GesturePoint(540, 1160),
                            GesturePoint(460, 1080),
                            GesturePoint(540, 1000),
                        ),
                        durationMs = 450,
                        smooth = true,
                    ),
                    GestureStroke(
                        points = listOf(GesturePoint(200, 900), GesturePoint(800, 900)),
                        durationMs = 250,
                    ),
                ),
                pauseMs = 50,
                simultaneous = false,
            ),
            "gesture_path simultaneous" to PhoneUiAction.GesturePath(
                strokes = listOf(
                    GestureStroke(
                        points = listOf(GesturePoint(200, 1200), GesturePoint(200, 800)),
                        durationMs = 300,
                    ),
                    GestureStroke(
                        points = listOf(GesturePoint(800, 1200), GesturePoint(800, 800)),
                        durationMs = 300,
                    ),
                ),
                simultaneous = true,
            ),
            "pinch" to PhoneUiAction.Pinch(
                x = 540,
                y = 1200,
                startDistance = 200,
                endDistance = 600,
                angleDeg = 45,
                rotationDeg = 15,
                durationMs = 350,
                returnTree = true,
                settleMs = 100,
            ),
            "global_action" to PhoneUiAction.GlobalAction(action = PhoneGlobalAction.BACK, returnTree = true),
            "hide_keyboard" to PhoneUiAction.HideKeyboard(returnTree = true, settleMs = 100),
            "wait_ms" to PhoneUiAction.WaitMs(ms = 250),
            "screenshot" to PhoneUiAction.Screenshot(maxWidth = 1080, quality = 75),
            "wait_for_ui minimal" to PhoneUiAction.WaitForUi(
                textContains = "Stopwatch",
                packageName = "com.example.clock",
                timeoutMs = 2_000,
            ),
            "wait_for_ui maximal" to PhoneUiAction.WaitForUi(
                textContains = "Prompt",
                textAny = listOf("DESCEND", "SURFACE", "corrects to"),
                textAbsent = "Loading",
                packageName = "com.brave.browser",
                imeVisible = true,
                timeoutMs = 6_000,
            ),
            "batch" to PhoneUiAction.Batch(
                steps = listOf(
                    PhoneUiStep.TapNode(index = 2, count = 2),
                    PhoneUiStep.Tap(x = 400, y = 800, count = 2),
                    PhoneUiStep.GesturePath(
                        strokes = listOf(
                            GestureStroke(
                                points = listOf(GesturePoint(100, 900), GesturePoint(500, 900)),
                                holdStartMs = 500,
                                durationMs = 300,
                                holdEndMs = 150,
                            ),
                        ),
                    ),
                    PhoneUiStep.Pinch(
                        x = 540,
                        y = 1200,
                        startDistance = 400,
                        endDistance = 150,
                        durationMs = 300,
                    ),
                    PhoneUiStep.WaitMs(ms = 300),
                    PhoneUiStep.HideKeyboard,
                    PhoneUiStep.SetText(index = 4, text = "hello", submit = false),
                    PhoneUiStep.WaitForUi(
                        textAny = listOf("DESCEND", "SURFACE"),
                        textAbsent = "Loading",
                        imeVisible = false,
                        timeoutMs = 5_000,
                    ),
                    PhoneUiStep.CaptureTree(maxNodes = 60, includeNonInteractive = false),
                ),
                stopOnError = true,
                returnTree = true,
                settleMs = 150,
            ),
            "scroll_collect minimal" to PhoneUiAction.ScrollCollect(),
            "scroll_collect maximal" to PhoneUiAction.ScrollCollect(
                index = 8,
                direction = ScrollDirection.DOWN,
                maxSwipes = 25,
                swipePercent = 65,
                settleMs = 350,
                stopOnUnchanged = 2,
                stopWhenText = "Suggested for you",
                viewIds = listOf("follow_list_username", "follow_list_subtitle"),
                returnTree = true,
            ),
        )
        for ((label, action) in uiActions) {
            val encoded = OutboundJson.encodeToJsonElement(PhoneUiAction.serializer(), action)
            validator.assertValid(encoded, "PhoneUiAction", label)
            val rpcJson = OutboundJson.encodeToJsonElement(
                NodeRpc.serializer(),
                NodeRpc.PhoneUi(action = action, auth = sampleAuth),
            )
            validator.assertValid(rpcJson, "NodeRpc", "NodeRpc.PhoneUi($label)")
        }
    }

    @Test
    fun allTwelveWireEnumsMatchOpenApiExhaustively() {
        assertEnumMatches("DeviceRole", DeviceRole.entries, DeviceRole.serializer())
        assertEnumMatches("InputSource", InputSource.entries, InputSource.serializer())
        assertEnumMatches("AttachmentKind", AttachmentKind.entries, AttachmentKind.serializer())
        assertEnumMatches("Lane", Lane.entries, Lane.serializer())
        assertEnumMatches("TurnStatus", TurnStatus.entries, TurnStatus.serializer())
        assertEnumMatches("TurnOrigin", TurnOrigin.entries, TurnOrigin.serializer())
        assertEnumMatches("ThreadRunState", ThreadRunState.entries, ThreadRunState.serializer())
        assertEnumMatches("StatusNoteKind", StatusNoteKind.entries, StatusNoteKind.serializer())
        assertEnumMatches("QuestionKind", QuestionKind.entries, QuestionKind.serializer())
        assertEnumMatches("FailReason", FailReason.entries, FailReason.serializer())
        assertEnumMatches("AgentState", AgentState.entries, AgentState.serializer())
        assertEnumMatches(
            "McpOAuthWarningKind",
            McpOAuthWarningKind.entries,
            McpOAuthWarningKind.serializer(),
        )
        assertEnumMatches("Actor", Actor.entries, Actor.serializer())
        assertEnumMatches("NodeErrorCode", NodeErrorCode.entries, NodeErrorCode.serializer())
        assertEnumMatches("Weekday", Weekday.entries, Weekday.serializer())
        assertEnumMatches("StopwatchCommand", StopwatchCommand.entries, StopwatchCommand.serializer())
        assertEnumMatches("AudioStream", AudioStream.entries, AudioStream.serializer())
        assertEnumMatches("RingerMode", RingerMode.entries, RingerMode.serializer())
        assertEnumMatches("MediaCommand", MediaCommand.entries, MediaCommand.serializer())
        assertEnumMatches("DndMode", DndMode.entries, DndMode.serializer())
        assertEnumMatches("ScrollDirection", ScrollDirection.entries, ScrollDirection.serializer())
        assertEnumMatches("PhoneGlobalAction", PhoneGlobalAction.entries, PhoneGlobalAction.serializer())
        assertEnumMatches("NodeUrgency", NodeUrgency.entries, NodeUrgency.serializer())
        assertEnumMatches("NodePresentationKind", NodePresentationKind.entries, NodePresentationKind.serializer())
    }

    @Test
    fun discriminatorMappingsExistInOpenApi() {
        val requestMapping = schemas["Request"]!!.jsonObject["discriminator"]!!.jsonObject["mapping"]!!.jsonObject
        for (tag in listOf(
            "ask",
            "attach",
            "answer_question",
            "cancel",
            "history_feed",
            "conversation_get",
            "turn_get",
            "turn_seen",
            "widget_action",
            "status",
        )) {
            assertTrue("Missing Request discriminator tag '$tag'", requestMapping.containsKey(tag))
        }

        val replyMapping = schemas["Reply"]!!.jsonObject["discriminator"]!!.jsonObject["mapping"]!!.jsonObject
        for (tag in listOf(
            "accepted",
            "progress",
            "chunk",
            "widget",
            "status_note",
            "question",
            "question_cleared",
            "inbox_queued",
            "inbox_removed",
            "reset",
            "answer",
            "failed",
            "thread_snapshot",
            "history_feed",
            "conversation",
            "turn",
            "status",
            "widget_action_result",
            "ok",
            "cancelled",
            "error",
        )) {
            assertTrue("Missing Reply discriminator tag '$tag'", replyMapping.containsKey(tag))
        }

        val clientFrameMapping = schemas["WsClientFrame"]!!.jsonObject["discriminator"]!!.jsonObject["mapping"]!!.jsonObject
        for (tag in listOf("request", "cancel_request", "ping", "node_presence", "node_rpc_response")) {
            assertTrue("Missing WsClientFrame discriminator tag '$tag'", clientFrameMapping.containsKey(tag))
        }

        val serverFrameMapping = schemas["WsServerFrame"]!!.jsonObject["discriminator"]!!.jsonObject["mapping"]!!.jsonObject
        for (tag in listOf("hello", "reply", "done", "pong", "error", "node_rpc_request", "push_event")) {
            assertTrue("Missing WsServerFrame discriminator tag '$tag'", serverFrameMapping.containsKey(tag))
        }

        val pushEventMapping = schemas["PushEvent"]!!.jsonObject["discriminator"]!!.jsonObject["mapping"]!!.jsonObject
        for (tag in listOf("present", "dismiss", "draft_dismiss", "notify_ack")) {
            assertTrue("Missing PushEvent discriminator tag '$tag'", pushEventMapping.containsKey(tag))
        }

        val nodeRpcMapping = schemas["NodeRpc"]!!.jsonObject["discriminator"]!!.jsonObject["mapping"]!!.jsonObject
        for (tag in listOf("phone_clock", "phone_device", "phone_notifications", "phone_ui", "clipboard_copy", "open_url")) {
            assertTrue("Missing NodeRpc discriminator tag '$tag'", nodeRpcMapping.containsKey(tag))
        }

        val nodeRpcResultMapping = schemas["NodeRpcResult"]!!.jsonObject["discriminator"]!!.jsonObject["mapping"]!!.jsonObject
        for (tag in listOf("ok", "phone_json", "phone_screenshot", "error")) {
            assertTrue("Missing NodeRpcResult discriminator tag '$tag'", nodeRpcResultMapping.containsKey(tag))
        }
    }

    private fun <T : Enum<T>> assertEnumMatches(
        schemaName: String,
        entries: List<T>,
        serializer: kotlinx.serialization.KSerializer<T>,
    ) {
        val expected = schemas[schemaName]!!.jsonObject["enum"]!!.jsonArray
            .map { it.jsonPrimitive.content }
            .toSet()
        val actual = entries.map { entry ->
            OutboundJson.encodeToJsonElement(serializer, entry).jsonPrimitive.content
        }.toSet()
        assertEquals("Enum mismatch for $schemaName", expected, actual)
    }

    private fun withFutureUnknown(obj: JsonObject): JsonObject = buildJsonObject {
        for ((k, v) in obj) put(k, v)
        put("__future_unknown_field__", buildJsonObject { put("nested", true) })
    }

    private companion object {
        const val SAMPLE_CSR_PEM =
            "-----BEGIN CERTIFICATE REQUEST-----\nMIIBAw==\n-----END CERTIFICATE REQUEST-----\n"
        const val SAMPLE_CERT_PEM =
            "-----BEGIN CERTIFICATE-----\nMIIBAw==\n-----END CERTIFICATE-----\n"
        const val SAMPLE_CA_PEM =
            "-----BEGIN CERTIFICATE-----\nMIIBAw==\n-----END CERTIFICATE-----\n"
    }
}

private class OpenApiSchemaValidator(
    private val root: JsonObject,
) {
    fun assertValid(instance: JsonElement, schemaName: String, context: String) {
        val errors = mutableListOf<String>()
        val schema = resolveRef("#/components/schemas/$schemaName")
        validate(instance, schema, path = "$", errors = errors)
        assertTrue(
            "Schema validation failed for $context against $schemaName:\n${errors.joinToString("\n")}\nJSON: $instance",
            errors.isEmpty(),
        )
    }

    private fun resolveRef(ref: String): JsonElement {
        require(ref.startsWith("#/")) { "Only local JSON refs are supported: $ref" }
        var current: JsonElement = root
        for (segment in ref.removePrefix("#/").split("/")) {
            val unescaped = segment.replace("~1", "/").replace("~0", "~")
            current = current.jsonObject[unescaped]
                ?: error("Unresolvable \$ref segment '$unescaped' in $ref")
        }
        return current
    }

    private fun validate(
        value: JsonElement,
        rawSchema: JsonElement,
        path: String,
        errors: MutableList<String>,
    ) {
        if (rawSchema is JsonPrimitive && rawSchema.booleanOrNull != null) {
            if (!rawSchema.booleanOrNull!!) {
                errors += "$path: schema is false (no value permitted)"
            }
            return
        }

        val schema = rawSchema.jsonObject
        val ref = schema["\$ref"]?.jsonPrimitive?.contentOrNull
        if (ref != null) {
            validate(value, resolveRef(ref), path, errors)
            return
        }

        // Discriminated union (OpenAPI oneOf + discriminator.mapping)
        val discriminator = schema["discriminator"]?.jsonObject
        if (discriminator != null) {
            val propName = discriminator["propertyName"]!!.jsonPrimitive.content
            val mapping = discriminator["mapping"]!!.jsonObject
            if (value !is JsonObject) {
                errors += "$path: expected object for discriminated union ($propName), got $value"
                return
            }
            val tag = value[propName]?.jsonPrimitive?.contentOrNull
            if (tag == null) {
                errors += "$path: missing string discriminator '$propName'"
                return
            }
            val targetRef = mapping[tag]?.jsonPrimitive?.contentOrNull
            if (targetRef == null) {
                errors += "$path: unknown discriminator '$propName' value '$tag'"
                return
            }
            validate(value, resolveRef(targetRef), path, errors)
            return
        }

        // allOf: merge properties/required when object schemas are combined, and check every branch
        val allOf = schema["allOf"]?.jsonArray
        if (allOf != null) {
            for (sub in allOf) {
                validate(value, sub, path, errors)
            }
        }

        // anyOf: valid if at least one branch produces zero errors
        val anyOf = schema["anyOf"]?.jsonArray
        if (anyOf != null) {
            val matched = anyOf.any { branch ->
                val branchErrors = mutableListOf<String>()
                validate(value, branch, path, branchErrors)
                branchErrors.isEmpty()
            }
            if (!matched) {
                errors += "$path: value $value did not match any branch of anyOf"
            }
        }

        // const
        schema["const"]?.let { expectedConst ->
            if (value != expectedConst) {
                errors += "$path: expected const $expectedConst, got $value"
            }
        }

        // enum
        schema["enum"]?.jsonArray?.let { enumValues ->
            if (enumValues.none { it == value }) {
                errors += "$path: value $value not in enum $enumValues"
            }
        }

        // type
        schema["type"]?.let { typeElem ->
            val allowedTypes = when (typeElem) {
                is JsonPrimitive -> listOf(typeElem.content)
                is JsonArray -> typeElem.map { it.jsonPrimitive.content }
                else -> emptyList()
            }
            if (allowedTypes.isNotEmpty() && allowedTypes.none { matchesType(value, it) }) {
                errors += "$path: expected type $allowedTypes, got $value"
                return
            }
        }

        // numeric bounds
        if (value is JsonPrimitive && value.doubleOrNull != null && !value.isString) {
            val numeric = value.doubleOrNull!!
            schema["minimum"]?.jsonPrimitive?.doubleOrNull?.let { min ->
                if (numeric < min) errors += "$path: $numeric < minimum $min"
            }
            schema["maximum"]?.jsonPrimitive?.doubleOrNull?.let { max ->
                if (numeric > max) errors += "$path: $numeric > maximum $max"
            }
        }

        // array items, prefixItems, and length bounds
        if (value is JsonArray) {
            schema["minItems"]?.jsonPrimitive?.longOrNull?.let { min ->
                if (value.size < min) errors += "$path: array size ${value.size} < minItems $min"
            }
            schema["maxItems"]?.jsonPrimitive?.longOrNull?.let { max ->
                if (value.size > max) errors += "$path: array size ${value.size} > maxItems $max"
            }
            schema["prefixItems"]?.jsonArray?.let { prefixSchemas ->
                prefixSchemas.forEachIndexed { idx, itemSchema ->
                    if (idx < value.size) {
                        validate(value[idx], itemSchema, "$path[$idx]", errors)
                    }
                }
            }
            schema["items"]?.let { itemSchema ->
                value.forEachIndexed { idx, item ->
                    validate(item, itemSchema, "$path[$idx]", errors)
                }
            }
        }

        // object required / properties / additionalProperties
        if (value is JsonObject) {
            schema["required"]?.jsonArray?.forEach { req ->
                val key = req.jsonPrimitive.content
                if (!value.containsKey(key)) {
                    errors += "$path: missing required field '$key'"
                }
            }
            val props = schema["properties"]?.jsonObject ?: JsonObject(emptyMap())
            for ((k, v) in value) {
                val propSchema = props[k]
                if (propSchema != null) {
                    validate(v, propSchema, "$path.$k", errors)
                } else {
                    val additional = schema["additionalProperties"]
                    if (additional is JsonPrimitive && additional.booleanOrNull == false) {
                        errors += "$path: unexpected additionalProperty '$k'"
                    }
                }
            }
        }
    }

    private fun matchesType(value: JsonElement, type: String): Boolean = when (type) {
        "null" -> value is JsonNull
        "object" -> value is JsonObject
        "array" -> value is JsonArray
        "string" -> value is JsonPrimitive && value.isString
        "boolean" -> value is JsonPrimitive && !value.isString && value.booleanOrNull != null
        "integer" -> value is JsonPrimitive && !value.isString && value.longOrNull != null
        "number" -> value is JsonPrimitive && !value.isString && value.doubleOrNull != null
        else -> error("Unsupported JSON Schema type '$type'")
    }
}
