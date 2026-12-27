// Where each method works (#456): a row per context and a switch per method that this computer has
// (#777). A row the administrator manages shows a padlock and cannot be changed. A change writes
// only the person's own layer, and only after the person's PIN (ADR-0018, amendment of 2026-12-06;
// #491): a toggled switch waits for the PIN, and Cancel puts the switches back. The Agent refuses
// what the defaults or the administrator do not allow, and the page says how the save ended.
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "methods.js" as Methods

ColumnLayout {
    id: section
    required property var settings
    readonly property var names: ({ login: "Logging in", unlock: "Unlocking the screen", sudo: "sudo", session: "Passkeys in apps" })
    readonly property var titles: ({ pin: "PIN", fingerprint: "Fingerprint", face: "Face" })
    readonly property var offered: Methods.offered(settings.fingersJson, settings.faceJson)
    readonly property int labelWidth: Kirigami.Units.gridUnit * 10
    readonly property int cellWidth: Kirigami.Units.gridUnit * 6
    // The layer a toggled switch would write, waiting for the PIN; empty when nothing waits.
    property string pendingText: ""
    // The switch that was toggled, { context, method, on }, until its change is saved, refused or cancelled.
    property var pending: null
    readonly property string result: settings.policyResult
    onResultChanged: if (result !== "saving" && result !== "saved") pending = null
    // After a save the policy is read again; until then the switch shows what was saved. A person's own layer
    // can only make the rules stricter, so a method may stay off although the save went well: then say so.
    property string notInForce: ""
    Timer {
        interval: 1000
        running: section.pending !== null && section.pendingText === "" && section.result === "saved"
        onTriggered: { section.notInForce = Methods.notInForce(section.pending, section.settings.policyJson); section.pending = null; }
    }
    readonly property bool locked: section.pendingText !== "" || section.settings.policyResult === "saving"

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
            QQC2.Label { text: section.names[line.modelData.context] || line.modelData.context; Layout.preferredWidth: section.labelWidth }
            Repeater {
                model: section.offered
                delegate: PolicySwitch {
                    required property string modelData
                    Layout.preferredWidth: section.cellWidth
                    allowed: line.modelData.methods[modelData]
                    waiting: section.pending !== null && section.pending.context === line.modelData.context && section.pending.method === modelData
                    chosen: waiting && section.pending.on
                    enabled: !line.modelData.managed && !section.locked
                    onChanged: on => {
                        var text = Methods.toggled(section.settings.userPolicy, section.settings.policyJson, line.modelData.context, modelData, on);
                        if (text === "") return;
                        section.pending = { context: line.modelData.context, method: modelData, on: on };
                        section.pendingText = text;
                        section.notInForce = "";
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
        objectName: "passkey-note"
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        text: Methods.passkeyNote(section.settings.policyJson, section.offered)
        visible: text !== ""
    }
    RowLayout {
        visible: section.pendingText !== ""
        QQC2.Label { objectName: "question"; text: Methods.question(section.pending) }
        Kirigami.PasswordField {
            id: pin
            placeholderText: ""
            onVisibleChanged: if (visible) forceActiveFocus()
            onAccepted: if (confirm.enabled) confirm.clicked()
            Keys.onEscapePressed: cancel.clicked()
        }
        QQC2.Button {
            id: confirm
            text: section.pending && section.pending.on ? "Turn on" : "Turn off"
            enabled: pin.text !== ""
            onClicked: {
                section.settings.setUserPolicyText(section.pendingText, pin.text);
                pin.text = "";
                section.pendingText = "";
            }
        }
        QQC2.Button {
            id: cancel
            text: "Cancel"
            onClicked: {
                pin.text = "";
                section.pendingText = "";
                section.pending = null;
                section.settings.refresh();
            }
        }
    }
    QQC2.Label {
        objectName: "policy-result"
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        text: section.notInForce || Methods.saveResultText(section.settings.policyResult)
    }
}
