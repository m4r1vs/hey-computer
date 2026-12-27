package io.github.m4r1vs.heycomputer.ui.components

import io.github.m4r1vs.heycomputer.notify.failReasonTitle
import io.github.m4r1vs.heycomputer.wire.FailReason
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SharedCopyTest {
    /** Also fails if the app no longer finds `/copy.json`, or a key in it is missing. */
    @Test
    fun parsesSharedCopyAndFormatsStepCounts() {
        val copy = SharedCopy.shared
        assertEquals("Hey Computer", copy.brand.app)
        assertEquals("Computer", copy.brand.ai)
        assertEquals("Ask Computer…", copy.ask.placeholder)
        assertEquals("Conversations", copy.sections.conversations)
        assertEquals("Active Conversations", copy.sections.activeConversations)
        assertEquals("Needs your input", copy.turn.needsInput)
        assertEquals("Input?", copy.turn.needsInputShort)
        assertEquals("1 step", copy.turn.steps(1))
        assertEquals("3 steps", copy.turn.steps(3))
    }

    @Test
    fun mapsEveryFailReasonConsistentlyWithNotificationPolicy() {
        val fail = SharedCopy.shared.fail
        val expected = mapOf(
            FailReason.CANCELLED to "Request cancelled",
            FailReason.TIMEOUT to "Request timed out",
            FailReason.LIMIT_REACHED to "Limit reached",
            FailReason.AGENT_DOWN to "Computer is not running",
            FailReason.KEYRING_LOCKED to "Keyring is locked",
            FailReason.AGENT_ERROR to "Computer refused the request",
            FailReason.DENIED to "Command refused",
            FailReason.EMPTY to "No answer",
            FailReason.UNCONFIGURED to "Automation is not set up",
            FailReason.NETWORK_ERROR to "Network error",
            null to "Request failed",
        )
        val reasons: List<FailReason?> = buildList {
            addAll(FailReason.entries)
            add(null)
        }
        for (reason in reasons) {
            val title = fail.title(reason)
            assertTrue("Missing expectation for $reason", expected.containsKey(reason))
            assertEquals("Fail title mismatch for $reason", expected[reason], title)
            assertEquals("Policy title mismatch for $reason", title, failReasonTitle(reason))
        }
    }

    @Test
    fun enforcesBrandingAndTypographyInvariants() {
        val raw = checkNotNull(SharedCopy::class.java.getResource("/copy.json")).readText()
        val root = Json.parseToJsonElement(raw)
        val strings = mutableListOf<Pair<String, String>>()

        fun collect(path: String, element: JsonElement) {
            when (element) {
                is JsonObject -> element.forEach { (k, v) ->
                    collect(if (path.isEmpty()) k else "$path.$k", v)
                }
                is JsonArray -> element.forEachIndexed { idx, v ->
                    collect("$path[$idx]", v)
                }
                is JsonPrimitive -> if (element.isString) {
                    strings += path to element.content
                }
            }
        }
        collect("", root)

        assertTrue("Expected strings in copy.json", strings.isNotEmpty())
        for ((path, value) in strings) {
            val lower = value.lowercase()
            assertFalse("$path must not contain 'Ask Hey Computer': $value", "ask hey computer" in lower)
            assertFalse("$path must not contain 'Ask the Computer': $value", "ask the computer" in lower)
            assertFalse("$path must not contain 'viewer': $value", "viewer" in lower)
            assertFalse("$path must not contain 'assistant': $value", "assistant" in lower)
            assertFalse("$path must use unicode ellipsis instead of '...': $value", "..." in value)
        }
    }
}
