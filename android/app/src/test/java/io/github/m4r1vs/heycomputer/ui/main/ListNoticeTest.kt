package io.github.m4r1vs.heycomputer.ui.main

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ListNoticeTest {
    @Test
    fun `what can be shown is shown, also after an error`() {
        assertNull(notice(all = 3, matching = 3, shown = 3, hasFailed = true))
        assertNull(notice(all = 3, matching = 1, shown = 1, isSearch = true, hasFailed = true))
    }

    @Test
    fun `an empty list is empty only once it was read`() {
        assertEquals(ListNotice.LOADING, notice(hasLoaded = false))
        assertEquals(ListNotice.EMPTY, notice())
        assertEquals(ListNotice.FAILED, notice(hasFailed = true))
    }

    @Test
    fun `nothing is found only once the server said so`() {
        assertNull(notice(all = 3, isSearch = true, isSearching = true))
        assertEquals(ListNotice.NOTHING_FOUND, notice(all = 3, isSearch = true))
        assertEquals(ListNotice.NOTHING_FOUND, notice(isSearch = true))
        assertEquals(ListNotice.SEARCH_FAILED, notice(all = 3, isSearch = true, hasFailed = true))
    }

    @Test
    fun `a search has an answer although the list was never read`() {
        assertEquals(ListNotice.NOTHING_FOUND, notice(isSearch = true, hasLoaded = false))
        assertNull(notice(isSearch = true, isSearching = true, hasLoaded = false))
    }

    @Test
    fun `it stays while the next letter is searched for`() {
        val last = ListNotice.NOTHING_FOUND
        assertEquals(last, notice(all = 3, isSearch = true, isSearching = true, last = last))
        assertNull(notice(all = 3, isSearch = true, isSearching = true, last = ListNotice.EMPTY))
    }

    @Test
    fun `the filter is to blame if there would be some without it`() {
        assertEquals(ListNotice.FILTERED_OUT, notice(all = 3, matching = 3))
        assertEquals(ListNotice.FILTERED_OUT, notice(all = 3, matching = 1, isSearch = true))
    }

    private fun notice(
        all: Int = 0,
        matching: Int = 0,
        shown: Int = 0,
        isSearch: Boolean = false,
        isSearching: Boolean = false,
        hasLoaded: Boolean = true,
        hasFailed: Boolean = false,
        last: ListNotice? = null,
    ) = listNotice(all, matching, shown, isSearch, isSearching, hasLoaded, hasFailed, last)
}
