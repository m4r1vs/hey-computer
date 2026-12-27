import Foundation

extension CanvasAssetResolver {
    @MainActor
    static func buildShellHTML(
        appState: AppState,
        topInset: Int,
        bottomInset: Int
    ) -> String {
        let nonce = generateCSPNonce()
        let themeManager = appState.themeManager
        let pref = themeManager.preference.rawValue
        let sysDark = themeManager.systemDark
        let resolved = themeManager.resolvedTheme
        let isDark = themeManager.isDark
        let palette = themeManager.effectivePalette
        let flags = appState.bootFlags

        let bootDict: [String: Any] = [
            "theme": pref,
            "systemDark": sysDark,
            "dropCap": flags.dropCap,
            "showTurnInfo": flags.showTurnInfo,
            "todayJournalPath": flags.todayJournalPath,
            "remarkableAvailable": flags.remarkableAvailable,
            "remarkableDir": flags.remarkableDir,
            "activatedDayPlanDates": flags.activatedDayPlanDates,
            "profileThinkingLabels": appState.profileThinkingLabels,
            "palette": [
                "primaryHex": palette.primaryHex,
                "secondaryHex": palette.secondaryHex,
                "primaryRgb": palette.primaryRgb,
                "secondaryRgb": palette.secondaryRgb,
                "onPrimaryHex": palette.onPrimaryHex,
            ],
            "insets": [
                "top": topInset,
                "bottom": bottomInset,
            ],
        ]

        let bootJSON: String
        if JSONSerialization.isValidJSONObject(bootDict),
           let data = try? JSONSerialization.data(withJSONObject: bootDict, options: []),
           let raw = String(data: data, encoding: .utf8)
        {
            bootJSON = escapeJSONForHTMLScript(raw)
        } else {
            bootJSON = "{}"
        }

        // The page may fetch nothing, so it carries what `turn.js` and `canvas.js` draw from.
        let turnLook = turnLook(bootAssetsDir: flags.assetsDir).map { String(decoding: $0, as: UTF8.self) } ?? "{}"
        let copyJSON = sharedCopyData(bootAssetsDir: flags.assetsDir).map { String(decoding: $0, as: UTF8.self) } ?? "{}"

        let csp = [
            "default-src 'none'",
            "script-src 'self' hc://app 'nonce-\(nonce)'",
            "style-src 'self' hc://app 'unsafe-inline'",
            "img-src 'self' hc://app hc://local data: https: http:",
            "font-src 'self' hc://app data:",
            "frame-src about: data:",
            "connect-src 'none'",
            "object-src 'none'",
            "base-uri 'none'",
            "form-action 'none'",
        ].joined(separator: "; ") + ";"

        let htmlClass = isDark ? "theme-dark dark" : "theme-light light"
        var bodyClasses: [String] = []
        if flags.dropCap { bodyClasses.append("drop-cap-enabled") }
        bodyClasses.append(flags.showTurnInfo ? "show-turn-info" : "hide-turn-info")
        let bodyClassAttr = bodyClasses.joined(separator: " ")

        let inlineStyle = [
            "--primary-color: \(escapeHTMLAttribute(palette.primaryRgb))",
            "--secondary-color: \(escapeHTMLAttribute(palette.secondaryRgb))",
            "--on-primary-color: \(escapeHTMLAttribute(palette.onPrimaryHex))",
            "--on-accent-color: \(escapeHTMLAttribute(palette.onPrimaryHex))",
            "--hc-top-inset: \(max(0, topInset))px",
            "--hc-bottom-inset: \(max(0, bottomInset))px",
        ].joined(separator: "; ")

        return """
        <!doctype html>
        <html lang="en" data-theme="\(escapeHTMLAttribute(pref))" data-system-dark="\(sysDark ? "true" : "false")" data-resolved-theme="\(escapeHTMLAttribute(resolved))" data-glass\(appState.isPrompt ? " data-prompt" : "") class="\(htmlClass)" style="\(inlineStyle)">
        <head>
          <meta charset="utf-8">
          <meta name="viewport" content="width=device-width, initial-scale=1">
          <meta http-equiv="Content-Security-Policy" content="\(escapeHTMLAttribute(csp))">
          <link rel="stylesheet" href="hc://app/viewer.css">
          <link rel="stylesheet" href="hc://app/turn.css">
          <link rel="stylesheet" href="hc://app/macos-canvas.css">
        </head>
        <body class="\(bodyClassAttr)">
          <script type="application/json" id="hc-boot-data">\(bootJSON)</script>
          <script type="application/json" id="hc-turn-look">\(escapeJSONForHTMLScript(turnLook))</script>
          <script type="application/json" id="hc-copy">\(escapeJSONForHTMLScript(copyJSON))</script>
          <main class="reading-shell" id="hc-reading-shell">
            <div class="reading-column" id="hc-reading-column"></div>
          </main>
          <script src="hc://app/widgets.js" nonce="\(nonce)"></script>
          <script src="hc://app/turn.js" nonce="\(nonce)"></script>
          <script src="hc://app/canvas.js" nonce="\(nonce)"></script>
        </body>
        </html>
        """
    }
}
