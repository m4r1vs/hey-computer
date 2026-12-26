package io.github.m4r1vs.heycomputer.wire

import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.json.Json

@OptIn(ExperimentalSerializationApi::class)
val OutboundJson: Json = Json {
    encodeDefaults = false
    explicitNulls = false
}

@OptIn(ExperimentalSerializationApi::class)
val InboundJson: Json = Json {
    ignoreUnknownKeys = true
    isLenient = false
    explicitNulls = false
}
