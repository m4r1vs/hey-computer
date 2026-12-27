package io.github.m4r1vs.heycomputer.markdown

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

/** What a piece of code is, for its color: in an answer and in a card alike. */
@Serializable
enum class CodeToken {
    @SerialName("fg") FOREGROUND,
    @SerialName("comment") COMMENT,
    @SerialName("doc") DOC,
    @SerialName("kw") KEYWORD,
    @SerialName("op") OPERATOR,
    @SerialName("str") STRING,
    @SerialName("fn") FUNCTION,
    @SerialName("entity") ENTITY,
    @SerialName("type") TYPE,
    @SerialName("prop") PROPERTY,
    @SerialName("num") NUMBER,
    @SerialName("meta") META,
}
