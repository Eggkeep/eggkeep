// The passkey section (#762; ADR-0027, amendment of 2026-12-26): the websites that have a passkey in the
// TPM, and after the PIN each passkey with its account and a button to delete it. The Agent keeps the list
// open for this page alone, for five minutes at most and until the screen locks; the names leave the page
// when it closes. The PIN goes to the Agent only through AgentSettings, over the PIN socket (ADR-0021).
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "passkeys.js" as Passkeys

ColumnLayout {
    id: section
    required property var settings
    readonly property var list: Passkeys.open(settings.passkeysJson)
    readonly property var websites: Passkeys.websites(settings.websitesJson)
    readonly property bool busy: settings.passkeysResult === "opening" || settings.passkeysResult === "deleting"
    // The passkey the person is asked about before it is deleted.
    property var asked: null
    spacing: Kirigami.Units.smallSpacing
    // Whether the keyboard was last used in this section. What it was on disappears when the list opens,
    // changes or closes; the focus then goes to the next thing to do here, and otherwise stays where the
    // person is typing.
    property bool inUse: false
    onListChanged: {
        asked = null;
        if (inUse) Qt.callLater(focusNext);
    }

    function focusNext() {
        if (list !== null) hide.forceActiveFocus(Qt.TabFocusReason);
        else if (pin.visible) pin.forceActiveFocus(Qt.TabFocusReason);
    }

    Connections {
        target: section.Window.window
        function onActiveFocusItemChanged() {
            var item = section.Window.activeFocusItem;
            // Not a control: Qt gives the focus to the window's own item when a control disappears.
            if (item === null || !item.activeFocusOnTab) return;
            while (item !== null && item !== section) item = item.parent;
            section.inUse = item === section;
        }
    }

    QQC2.Label {
        objectName: "websites"
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        textFormat: Text.PlainText
        visible: section.list === null
        text: Passkeys.introduction(section.settings.websitesJson)
    }
    Kirigami.FormLayout {
        Layout.fillWidth: true
        visible: section.list === null && section.websites !== null && section.websites.length > 0
        Kirigami.PasswordField {
            id: pin
            objectName: "passkeys-pin"
            placeholderText: ""
            Kirigami.FormData.label: "PIN:"
            onAccepted: if (show.enabled) show.clicked()
        }
        QQC2.Button {
            id: show
            objectName: "show-accounts"
            text: "Show accounts"
            enabled: pin.text !== "" && !section.busy
            onClicked: { section.settings.showPasskeys(pin.text); pin.text = ""; }
        }
    }
    Repeater {
        model: section.list || []
        delegate: ColumnLayout {
            id: row
            required property var modelData
            readonly property bool isAsked: section.asked !== null && section.asked === modelData.number
            Layout.fillWidth: true
            RowLayout {
                Layout.fillWidth: true
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0
                    QQC2.Label {
                        Layout.fillWidth: true
                        elide: Text.ElideMiddle
                        textFormat: Text.PlainText
                        font.bold: true
                        text: row.modelData.website
                    }
                    QQC2.Label {
                        objectName: "account"
                        Layout.fillWidth: true
                        elide: Text.ElideRight
                        textFormat: Text.PlainText
                        text: Passkeys.account(row.modelData) + "  ·  " + Passkeys.made(row.modelData, Qt.locale())
                    }
                }
                QQC2.Button {
                    objectName: "delete"
                    text: "Delete"
                    Accessible.name: "Delete the passkey of " + Passkeys.account(row.modelData) + " at " + row.modelData.website
                    enabled: !section.busy && !row.isAsked
                    onClicked: section.asked = row.modelData.number
                }
            }
            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                visible: row.isAsked
                text: Passkeys.warning()
            }
            RowLayout {
                visible: row.isAsked
                QQC2.Button {
                    objectName: "cancel"
                    text: "Cancel"
                    // The Delete button that was pressed is off now; the safe answer takes the keyboard.
                    onVisibleChanged: if (visible && section.inUse) forceActiveFocus(Qt.TabFocusReason)
                    onClicked: { section.asked = null; Qt.callLater(section.focusNext); }
                }
                QQC2.Button {
                    objectName: "really-delete"
                    text: "Delete this passkey"
                    icon.name: "edit-delete"
                    onClicked: { section.asked = null; section.settings.deletePasskey(row.modelData.number); }
                }
            }
        }
    }
    QQC2.Label {
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        visible: section.list !== null && section.list.length === 0
        text: "No passkey is left on this list."
    }
    QQC2.Button {
        id: hide
        objectName: "hide-accounts"
        visible: section.list !== null
        text: "Hide accounts"
        onClicked: section.settings.hidePasskeys()
    }
    QQC2.Label {
        objectName: "passkeys-result"
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        text: Passkeys.resultText(section.settings.passkeysResult)
        visible: text !== ""
    }
    QQC2.Label {
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        font: Kirigami.Theme.smallFont
        visible: section.list !== null || (section.websites !== null && section.websites.length > 0)
        text: Passkeys.unlisted + " " + Passkeys.portable
    }
}
