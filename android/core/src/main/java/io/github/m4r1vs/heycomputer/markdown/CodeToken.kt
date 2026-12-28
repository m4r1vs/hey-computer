package io.github.m4r1vs.heycomputer.markdown

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/** What a piece of code is, for its look ([CodeLook]): in an answer and in a card alike. */
@Serializable
enum class CodeToken {
    @SerialName("fg") FOREGROUND,
    @SerialName("comment") COMMENT,
    @SerialName("kw") KEYWORD,
    @SerialName("decl") DECLARATION,
    @SerialName("num") NUMBER,
    @SerialName("op") OPERATOR,
    @SerialName("type") TYPE,
    @SerialName("prim") PRIMITIVE,
    @SerialName("str") STRING,
    @SerialName("fn") FUNCTION,
    @SerialName("const") CONSTANT,
    @SerialName("meta") META,
    @SerialName("module") MODULE,
    @SerialName("del") DELETED,
    @SerialName("title") TITLE,
    @SerialName("strong") STRONG,
    @SerialName("em") EMPHASIS,
}

/** How a [CodeToken] looks: `assets/code.json`, which every host reads. The colors are `#rrggbb`. */
@Serializable
data class CodeLook(
    val light: String,
    val dark: String,
    val italic: Boolean = false,
    val bold: Boolean = false,
) {
    /** `0xAARRGGBB` */
    fun argb(isDark: Boolean): Long = 0xFF000000 or (if (isDark) dark else light).removePrefix("#").toLong(16)

    companion object {
        /** Of every token, which a test sees to. */
        val shared: Map<CodeToken, CodeLook> by lazy {
            val file = checkNotNull(CodeLook::class.java.getResource("/code.json")) { "code.json is not in the app" }
            Json.decodeFromString(file.readText())
        }

        fun of(token: CodeToken): CodeLook = shared.getValue(token)
    }
}
