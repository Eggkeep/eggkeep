// The passkey section (#762; ADR-0027, amendment of 2026-12-26): the websites that have a passkey in the
// TPM, and after the PIN each passkey with its account and a button to delete it. The Agent keeps the list
// open for this page alone, for five minutes at most and until the screen locks; the names leave the page
// when it closes. The PIN is typed in Linux Hello's own window, never here (#879).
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
    property bool copies: false // whether the page also speaks of the passkeys that can be copied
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
        else if (show.visible) show.forceActiveFocus(Qt.TabFocusReason);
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

    // The first letter of a website in a circle, so that a long list can be found by eye.
    component Letter: Rectangle {
        property string of: ""
        implicitWidth: Kirigami.Units.gridUnit * 1.6
        implicitHeight: implicitWidth
        radius: width / 2
        color: Kirigami.Theme.highlightColor
        // White is hard to read on Breeze's blue, so the letter is black on every ground that is not dark.
        readonly property bool pale: 0.21 * color.r + 0.72 * color.g + 0.07 * color.b > 0.45
        QQC2.Label {
            anchors.centerIn: parent
            text: parent.of.charAt(0).toUpperCase()
            textFormat: Text.PlainText
            font.bold: true
            color: parent.pale ? "black" : "white"
        }
    }

    // No list, or nothing on it: one sentence.
    QQC2.Label {
        objectName: "introduction"
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        textFormat: Text.PlainText
        visible: section.list === null && !websitesFrame.visible
        text: Passkeys.introduction(section.settings.websitesJson)
    }
    // What the person has: first whether the accounts show, with the button for it, then the websites.
    Frame {
        id: websitesFrame
        objectName: "websites"
        visible: section.list !== null || (section.websites !== null && section.websites.length > 0)
        RowLayout {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.largeSpacing
            Layout.leftMargin: Kirigami.Units.gridUnit
            Layout.rightMargin: Kirigami.Units.gridUnit
            spacing: Kirigami.Units.largeSpacing
            Kirigami.Icon { source: section.list === null ? "object-locked" : "object-unlocked"; implicitWidth: Kirigami.Units.iconSizes.smallMedium; implicitHeight: implicitWidth }
            ColumnLayout {
                Layout.fillWidth: true
                spacing: 0
                QQC2.Label { objectName: "accounts-title"; Layout.fillWidth: true; wrapMode: Text.WordWrap; font.bold: true; text: Passkeys.accountsTitle(section.list !== null) }
                QQC2.Label { objectName: "accounts-words"; Layout.fillWidth: true; wrapMode: Text.WordWrap; text: Passkeys.accountsWords(section.list !== null) }
            }
            QQC2.Button {
                id: show
                objectName: "show-accounts"
                visible: section.list === null
                text: "Show accounts…"
                highlighted: true
                enabled: !section.busy
                onClicked: section.settings.showPasskeys()
            }
            QQC2.Button {
                id: hide
                objectName: "hide-accounts"
                visible: section.list !== null
                text: "Hide accounts"
                icon.name: "password-show-off"
                onClicked: section.settings.hidePasskeys()
            }
        }
        // Hidden: the names of the websites alone.
        Repeater {
            model: section.list === null ? section.websites || [] : []
            delegate: ColumnLayout {
                id: site
                required property string modelData
                Layout.fillWidth: true
                spacing: 0
                Kirigami.Separator { Layout.fillWidth: true }
                RowLayout {
                    Layout.fillWidth: true
                    Layout.margins: Kirigami.Units.smallSpacing
                    Layout.leftMargin: Kirigami.Units.gridUnit
                    Layout.rightMargin: Kirigami.Units.gridUnit
                    spacing: Kirigami.Units.smallSpacing
                    Letter { of: site.modelData }
                    QQC2.Label {
                        objectName: "website"
                        Layout.fillWidth: true
                        elide: Text.ElideMiddle
                        textFormat: Text.PlainText
                        text: site.modelData
                    }
                }
            }
        }
        // Open: each website once, with its accounts below it.
        Repeater {
            model: Passkeys.arranged(section.list || [])
            delegate: ColumnLayout {
                id: row
                required property var modelData
                readonly property bool isAsked: section.asked !== null && section.asked === modelData.number
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing
                Kirigami.Separator { visible: row.modelData.first; Layout.fillWidth: true }
                RowLayout {
                    visible: row.modelData.first
                    Layout.fillWidth: true
                    Layout.leftMargin: Kirigami.Units.gridUnit
                    Layout.rightMargin: Kirigami.Units.gridUnit
                    Layout.topMargin: Kirigami.Units.smallSpacing
                    spacing: Kirigami.Units.smallSpacing
                    Letter { of: row.modelData.website }
                    QQC2.Label {
                        objectName: "website-heading"
                        Layout.fillWidth: true
                        elide: Text.ElideMiddle
                        textFormat: Text.PlainText
                        font { bold: true; pointSize: Kirigami.Theme.defaultFont.pointSize * 1.15 }
                        text: row.modelData.website
                    }
                }
                RowLayout {
                    Layout.fillWidth: true
                    Layout.leftMargin: Kirigami.Units.gridUnit * 2.6 + Kirigami.Units.smallSpacing
                    Layout.rightMargin: Kirigami.Units.gridUnit
                    Layout.bottomMargin: Kirigami.Units.smallSpacing
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 0
                        QQC2.Label {
                            objectName: "account"
                            Layout.fillWidth: true
                            elide: Text.ElideRight
                            textFormat: Text.PlainText
                            text: Passkeys.account(row.modelData)
                        }
                        QQC2.Label {
                            objectName: "made"
                            Layout.fillWidth: true
                            font: Kirigami.Theme.smallFont
                            color: Kirigami.Theme.disabledTextColor
                            text: Passkeys.made(row.modelData, Qt.locale())
                        }
                    }
                    QQC2.Button {
                        objectName: "delete"
                        text: "Delete"
                        icon.name: "edit-delete"
                        Accessible.name: "Delete the passkey of " + Passkeys.account(row.modelData) + " at " + row.modelData.website
                        enabled: !section.busy && !row.isAsked
                        onClicked: section.asked = row.modelData.number
                    }
                }
                Rectangle {
                    visible: row.isAsked
                    Layout.fillWidth: true
                    Layout.leftMargin: Kirigami.Units.gridUnit * 2.6 + Kirigami.Units.smallSpacing
                    Layout.rightMargin: Kirigami.Units.gridUnit
                    Layout.bottomMargin: Kirigami.Units.smallSpacing
                    implicitHeight: question.implicitHeight + 2 * Kirigami.Units.largeSpacing
                    radius: 6
                    color: Qt.tint(Kirigami.Theme.backgroundColor, Qt.alpha(Kirigami.Theme.negativeTextColor, 0.15))
                    border { width: 2; color: Kirigami.Theme.negativeTextColor }
                    ColumnLayout {
                        id: question
                        anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; margins: Kirigami.Units.largeSpacing }
                        QQC2.Label {
                            objectName: "question"
                            Layout.fillWidth: true
                            wrapMode: Text.Wrap
                            textFormat: Text.PlainText
                            font.bold: true
                            text: Passkeys.question(row.modelData)
                        }
                        QQC2.Label {
                            Layout.fillWidth: true
                            wrapMode: Text.WordWrap
                            text: Passkeys.warning()
                        }
                        RowLayout {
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
            }
        }
    }
    QQC2.Label {
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        visible: section.list !== null && section.list.length === 0
        text: "No passkey is left on this list."
    }
    Feedback {
        objectName: "passkeys-feedback"
        result: section.settings.passkeysResult
        text: Passkeys.resultText(section.settings.passkeysResult)
        onAcknowledged: section.focusNext()
    }
    QQC2.Label {
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        font: Kirigami.Theme.smallFont
        opacity: 0.75
        visible: websitesFrame.visible
        text: Passkeys.unlisted + (section.copies ? " " + Passkeys.portable : "")
    }
}
