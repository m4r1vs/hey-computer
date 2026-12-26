package io.github.m4r1vs.heycomputer.control

import java.util.Locale

/**
 * Token-aware launcher app lookup shared by `launch_app(app_name)` and `list_apps(query)`.
 *
 * Vendor apps often expose a short launcher label (e.g. `"Notes"`) whose vendor name only appears
 * in the package id (`"com.samsung.android.app.notes"`). Matching all query tokens across both
 * label and package lets queries like `"Samsung Notes"` resolve on the first try.
 */
internal object AppMatcher {
    private val TOKEN_SPLIT = Regex("[^a-zA-Z0-9]+")

    fun tokensOf(text: String): List<String> =
        text.trim()
            .lowercase(Locale.ROOT)
            .split(TOKEN_SPLIT)
            .filter { it.isNotEmpty() }

    fun matches(query: String, label: String, packageName: String): Boolean {
        val needle = query.trim()
        if (needle.isEmpty()) return true
        if (label.contains(needle, ignoreCase = true) || packageName.contains(needle, ignoreCase = true)) {
            return true
        }
        val tokens = tokensOf(needle)
        if (tokens.isEmpty()) return false
        val haystack = "${label.lowercase(Locale.ROOT)} ${packageName.lowercase(Locale.ROOT)}"
        return tokens.all { it in haystack }
    }

    fun bestMatch(query: String, apps: List<Pair<String, String>>): Pair<String, String>? {
        val needle = query.trim()
        if (needle.isEmpty()) return null
        val tokens = tokensOf(needle)
        return apps
            .asSequence()
            .filter { (label, pkg) -> matches(needle, label, pkg) }
            .minWithOrNull(
                compareBy<Pair<String, String>>(
                    { (label, pkg) -> tierOf(needle, label, pkg) },
                    { (label, _) ->
                        // For token matches, prefer apps where more query tokens hit the label itself.
                        val lowerLabel = label.lowercase(Locale.ROOT)
                        -tokens.count { it in lowerLabel }
                    },
                    { (label, _) -> label.length },
                    { (label, _) -> label.lowercase(Locale.ROOT) },
                    { (_, pkg) -> pkg },
                ),
            )
    }

    private fun tierOf(needle: String, label: String, pkg: String): Int = when {
        label.equals(needle, ignoreCase = true) || pkg.equals(needle, ignoreCase = true) -> 0
        label.startsWith(needle, ignoreCase = true) -> 1
        label.contains(needle, ignoreCase = true) -> 2
        pkg.contains(needle, ignoreCase = true) -> 3
        else -> 4
    }
}
