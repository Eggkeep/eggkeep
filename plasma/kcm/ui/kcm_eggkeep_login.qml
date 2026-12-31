// The page Login page (#960, ADR-0039): Eggkeep's own login screen on or off, its wallpaper, and the person's picture.
import QtQuick
import QtQuick.Layouts
import io.github.Eggkeep.AgentLink
import "login.js" as Words

Page {
    id: page
    needsAgent: false // SDDM can be brought back also when Eggkeep does not run
    state: Words.state(screen.known, screen.installed, screen.enabled)
    act: Words.offer(screen.known, screen.installed, screen.enabled)
    actReady: screen.result !== "saving"
    onActed: section.turn(!screen.enabled)

    LoginPage { id: screen; Component.onCompleted: refresh() }
    WhenBack { onBack: screen.refresh() }
    LoginSection { id: section; objectName: "login"; Layout.fillWidth: true; login: screen; visible: screen.known }
}
