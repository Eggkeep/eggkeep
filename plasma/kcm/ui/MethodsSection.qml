// Where each method works (#456): a row per context and a switch per method that this computer has
// (#777). A row the administrator manages shows a padlock and cannot be changed. A change writes
// only the person's own layer, and only after the person's PIN (ADR-0018, amendment of 2026-12-06;
// #491). Toggled switches wait together: Apply asks for one PIN for all of them, in Linux Hello's own window (#879); Undo puts them back (#774). The Agent refuses
// what the defaults or the administrator do not allow, and the page says how the save ended.
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "methods.js" as Methods
import "feedback.js" as Kinds

ColumnLayout {
    id: section
    required property var settings
    readonly property var names: ({ login: "Logging in", unlock: "Unlocking the screen", sudo: "Administrator tasks", session: "Passkeys in apps" })
    // The rules of sudo hold for KDE's window too (P-100); where that window does not take a PIN, they change nothing there.
    readonly property var also: ({ sudo: "sudo, and KDE's password window where it takes your PIN" })
    readonly property var titles: ({ pin: "PIN", fingerprint: "Fingerprint", face: "Face" })
    readonly property var offered: Methods.offered(settings.fingersJson, settings.faceJson)
    readonly property int labelWidth: Kirigami.Units.gridUnit * 10
    readonly property int cellWidth: Kirigami.Units.gridUnit * 6
    // The switches that were toggled and are not applied yet, [{ context, method, on }].
    property var changes: []
    readonly property string result: settings.policyResult
    // After a refusal the changes still wait, and the person can press Apply again.
    onResultChanged: if (sent && result !== "saving") { sent = false; applied = result === "saved"; }
    property bool sent: false
    // A person's own layer can only make the rules stricter, so a method may stay off although the save went
    // well: then say so. The policy is read again after a save, which takes a moment.
    property string notInForce: ""
    Timer {
        interval: 1000
        running: section.changes.length > 0 && !section.sent && section.applied
        onTriggered: { section.notInForce = Methods.notInForce(section.changes, section.settings.policyJson); section.changes = []; section.applied = false; }
    }
    property bool applied: false
    readonly property bool locked: applied || result === "saving"
    function apply() {
        sent = true;
        settings.setUserPolicyText(Methods.changedLayer(settings.userPolicy, settings.policyJson, changes));
    }

    RowLayout {
        QQC2.Label { text: ""; Layout.preferredWidth: section.labelWidth }
        Repeater {
            model: section.offered
            delegate: QQC2.Label { required property string modelData; text: section.titles[modelData]; Layout.preferredWidth: section.cellWidth }
        }
    }
    Repeater {
        model: Methods.table(section.settings.policyJson)
        delegate: RowLayout {
            id: line
            required property var modelData
            ColumnLayout {
                Layout.preferredWidth: section.labelWidth
                Layout.maximumWidth: section.labelWidth
                spacing: 0
                QQC2.Label { objectName: "place-" + line.modelData.context; Layout.fillWidth: true; text: section.names[line.modelData.context] || line.modelData.context }
                QQC2.Label {
                    objectName: "also-" + line.modelData.context
                    Layout.fillWidth: true
                    wrapMode: Text.WordWrap
                    font: Kirigami.Theme.smallFont
                    opacity: 0.75
                    visible: text !== ""
                    text: section.also[line.modelData.context] || ""
                }
            }
            Repeater {
                model: section.offered
                delegate: RowLayout {
                    id: place
                    required property string modelData
                    readonly property string shows: Methods.cell(line.modelData, modelData)
                    objectName: "cell-" + line.modelData.context + "-" + modelData
                    Layout.preferredWidth: section.cellWidth
                    PolicySwitch {
                        visible: place.shows === "switch"
                        allowed: line.modelData.methods[place.modelData]
                        readonly property var change: Methods.changeOf(section.changes, line.modelData.context, place.modelData)
                        waiting: change !== null
                        chosen: change !== null && change.on
                        enabled: !line.modelData.managed && !section.locked
                        onChanged: on => {
                            section.notInForce = "";
                            section.changes = Methods.withChange(section.changes, section.settings.policyJson, line.modelData.context, place.modelData, on);
                        }
                    }
                    // In place of a switch that could change nothing; the text below the table says why.
                    QQC2.Label { visible: place.shows === "never"; text: "never"; opacity: 0.75 }
                    Kirigami.Icon {
                        visible: place.shows === "admin"
                        source: "object-locked"
                        implicitWidth: Kirigami.Units.iconSizes.small
                        implicitHeight: implicitWidth
                        Accessible.role: Accessible.StaticText
                        Accessible.name: "Off. Only an administrator can turn this on."
                        QQC2.ToolTip.visible: over.hovered
                        QQC2.ToolTip.text: Accessible.name
                        HoverHandler { id: over }
                    }
                }
            }
            Kirigami.Icon {
                source: "object-locked"
                visible: line.modelData.managed
                implicitWidth: Kirigami.Units.iconSizes.small
                implicitHeight: implicitWidth
                QQC2.ToolTip.visible: hover.hovered
                QQC2.ToolTip.text: "Your administrator decides this."
                HoverHandler { id: hover }
            }
        }
    }
    QQC2.Label {
        id: note
        objectName: "passkey-note"
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        text: Methods.passkeyNote(section.settings.policyJson, section.offered)
        visible: text !== ""
    }
    MoreInformation { settings: section.settings; answer: "no-face"; about: "your face and passkeys"; visible: note.visible }
    QQC2.Label {
        objectName: "waiting"
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        font.bold: true
        text: Methods.waitingText(section.changes)
        visible: text !== "" && !section.applied
    }
    RowLayout {
        visible: section.changes.length > 0 && !section.locked
        QQC2.Button { objectName: "apply"; text: "Apply"; onClicked: section.apply() }
        QQC2.Button { objectName: "undo"; text: "Undo"; onClicked: section.changes = [] }
    }
    Feedback {
        objectName: "policy-feedback"
        result: section.settings.policyResult
        kind: section.notInForce !== "" ? "bad" : Kinds.kind(section.settings.policyResult)
        text: section.notInForce || Methods.saveResultText(section.settings.policyResult)
    }
    // The face for sudo: possible, at the administrator's own risk, and how (#774).
    ColumnLayout {
        id: faceForSudo
        objectName: "face-for-sudo"
        property bool open: false
        Layout.fillWidth: true
        Layout.topMargin: Kirigami.Units.largeSpacing
        visible: Methods.explainsFaceForSudo(section.settings.policyJson, section.offered)
        QQC2.Label { font.bold: true; text: "Your face for sudo" }
        QQC2.Label { Layout.fillWidth: true; wrapMode: Text.WordWrap; text: Methods.faceForSudoText() }
        MoreInformation { settings: section.settings; answer: "sudo-face"; about: "your face for sudo" }
        QQC2.Button { text: faceForSudo.open ? "Hide" : "How to allow it"; onClicked: faceForSudo.open = !faceForSudo.open }
        // A field that is read only, so that the lines can be copied.
        QQC2.TextArea {
            objectName: "face-for-sudo-steps"
            Layout.fillWidth: true
            visible: faceForSudo.open
            readOnly: true
            wrapMode: Text.WrapAnywhere
            textFormat: Text.PlainText
            text: Methods.faceForSudoSteps()
        }
    }
}
