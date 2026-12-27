package io.github.m4r1vs.heycomputer.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ConversationDeepLinkTest {
    @Test
    fun parsesConversationId() {
        assertEquals(
            ConversationDeepLink.Conversation(42L),
            ConversationDeepLink.parse(ConversationDeepLink.conversationUri(42L)),
        )
        assertEquals(
            ConversationDeepLink.Conversation(0L),
            ConversationDeepLink.parse("heycomputer://conversation/0"),
        )
    }

    @Test
    fun parsesConversationsList() {
        assertEquals(
            ConversationDeepLink.Conversations,
            ConversationDeepLink.parse(ConversationDeepLink.conversationsUri()),
        )
        assertEquals(
            ConversationDeepLink.Conversations,
            ConversationDeepLink.parse("heycomputer://conversations/"),
        )
    }

    @Test
    fun parsesPairWatch() {
        assertEquals(
            ConversationDeepLink.PairWatch,
            ConversationDeepLink.parse(ConversationDeepLink.pairWatchUri()),
        )
        assertNull(ConversationDeepLink.parse("heycomputer://pair-watch/extra"))
    }

    @Test
    fun roundTripsWearPairingPayload() {
        val raw = "https://hc.example.com/pair#t=abcdefghijklmnopqrstuvwxyz123456"
        val link = PairingLink.parse(raw)!!
        val decoded = WearPairingProtocol.decodePairingLink(WearPairingProtocol.encodePairingLink(link))
        assertEquals(link.dashboardUrl, decoded?.dashboardUrl)
        assertEquals(link.token, decoded?.token)
        assertNull(WearPairingProtocol.decodePairingLink(byteArrayOf()))
        assertNull(WearPairingProtocol.decodePairingLink("not-a-link".toByteArray()))
    }

    @Test
    fun rejectsInvalidDeepLinks() {
        assertNull(ConversationDeepLink.parse(null))
        assertNull(ConversationDeepLink.parse(""))
        assertNull(ConversationDeepLink.parse("https://hc.example.com/conversation/42"))
        assertNull(ConversationDeepLink.parse("heycomputer://conversation/"))
        assertNull(ConversationDeepLink.parse("heycomputer://conversation/-1"))
        assertNull(ConversationDeepLink.parse("heycomputer://conversation/abc"))
        assertNull(ConversationDeepLink.parse("heycomputer://conversation/42/extra"))
        assertNull(ConversationDeepLink.parse("heycomputer://conversations/extra"))
        assertNull(ConversationDeepLink.parse("heycomputer://unknown/42"))
    }
}
