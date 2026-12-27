package io.github.m4r1vs.heycomputer.ui.composer

/** What a card has for the composer. Nothing of it is sent before the reader does so. */
internal class ComposerOffer(
    val text: String,
    /** Stands there while nothing is written. */
    val hint: String?,
)
