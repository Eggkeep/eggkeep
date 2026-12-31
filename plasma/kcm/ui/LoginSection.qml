// What a person chooses for the login screen: a small view of how it looks, the wallpaper, which an administrator has to
// agree to because everybody sees it, and the person's own picture (#960, ADR-0039).
import QtCore
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "login.js" as Words

ColumnLayout {
    id: section
    required property var login
    property string change: "" // which change `result` is about, a key of Words.DONE
    readonly property bool ready: login.result !== "saving"
    // Something that AccountsService and the login screen's folder keep under the same name is loaded again.
    readonly property string again: "?" + login.version
    spacing: Kirigami.Units.largeSpacing

    function turn(on) { change = on ? "on" : "off"; login.changeEnabled(on); }
    function takeWallpaper(file) { change = "wallpaper"; login.changeWallpaper(file); }
    // AccountsService takes a picture of one megabyte at most, so a small square copy is drawn first.
    function takePicture(file) { change = "picture"; small.source = ""; small.source = file; }

    Feedback {
        objectName: "told"
        result: section.login.result === "cancelled" ? "closed" : section.login.result
        text: Words.told(section.login.result, section.change)
        onAcknowledged: section.login.result = ""
    }

    Frame {
        Rectangle {
            id: view
            objectName: "view"
            Layout.alignment: Qt.AlignHCenter
            Layout.margins: Kirigami.Units.gridUnit
            implicitWidth: Kirigami.Units.gridUnit * 20
            implicitHeight: implicitWidth * 9 / 16
            radius: 6
            clip: true
            color: "#1d2433"
            visible: section.login.installed
            Accessible.role: Accessible.Graphic
            Accessible.name: "A small view of the login screen"
            Image {
                objectName: "view-wallpaper"
                anchors.fill: parent
                source: section.login.wallpaper ? "file:///var/lib/eggkeep-login-screen/wallpaper" + section.again : ""
                sourceSize.width: 800
                fillMode: Image.PreserveAspectCrop
                cache: false
                asynchronous: true
                Rectangle { anchors.fill: parent; color: "#1d2433"; opacity: 0.55; visible: parent.status === Image.Ready }
            }
            Column {
                anchors.centerIn: parent
                spacing: 8
                Kirigami.Icon {
                    objectName: "view-picture"
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: Kirigami.Units.gridUnit * 3; height: width
                    source: section.login.picture ? "file://" + section.login.picture : "user-identity"
                    fallback: "user-identity"
                }
                Row {
                    anchors.horizontalCenter: parent.horizontalCenter
                    spacing: 14
                    Repeater {
                        model: ["pin", "fingerprint", "face"]
                        delegate: MethodPicture { required property string modelData; kind: modelData; width: 26; height: 26 }
                    }
                }
            }
        }
        TaskRow {
            visible: section.login.installed
            line: true
            title: "Wallpaper"
            words: "A PNG or JPEG picture. Everybody who uses this computer sees it, so an administrator has to agree."
            action: "Choose a picture…"
            actionName: "choose-wallpaper"
            ready: section.ready
            onActed: { files.wanted = "wallpaper"; files.open(); }
        }
        TaskRow {
            visible: section.login.installed && section.login.wallpaper
            title: "Without a wallpaper"
            words: "The login screen gets its plain colour back."
            action: "Remove the wallpaper"
            actionName: "remove-wallpaper"
            ready: section.ready
            onActed: { section.change = "noWallpaper"; section.login.removeWallpaper(); }
        }
        TaskRow {
            line: section.login.installed
            title: "Your picture"
            words: "The login screen and the desktop show it beside your name. It is yours alone to change."
            action: "Choose a picture…"
            actionName: "choose-picture"
            ready: section.ready
            onActed: { files.wanted = "picture"; files.open(); }
        }
        TaskRow {
            visible: section.login.picture !== ""
            title: "Without your picture"
            words: "The first letter of your name is shown."
            action: "Remove your picture"
            actionName: "remove-picture"
            ready: section.ready
            onActed: { section.change = "noPicture"; section.login.removePicture(); }
        }
    }

    FileDialog {
        id: files
        property string wanted: ""
        title: wanted === "picture" ? "Choose your picture" : "Choose a wallpaper for the login screen"
        nameFilters: ["Pictures (*.png *.jpg *.jpeg)"]
        currentFolder: StandardPaths.writableLocation(StandardPaths.PicturesLocation)
        onAccepted: wanted === "picture" ? section.takePicture(selectedFile) : section.takeWallpaper(selectedFile)
    }

    // The small copy: 512 pixels square, cut from the middle.
    Item {
        id: square
        visible: false
        width: 512; height: 512
        layer.enabled: true
        Image {
            id: small
            objectName: "small"
            anchors.fill: parent
            sourceSize.width: 1024
            fillMode: Image.PreserveAspectCrop
            cache: false
            onStatusChanged: {
                if (status === Image.Error) section.login.result = "NotAPicture";
                if (status !== Image.Ready) return;
                square.grabToImage(function (copy) {
                    if (copy.saveToFile(section.login.pictureCopy)) section.login.takePictureCopy();
                    else section.login.result = "Failed";
                }, Qt.size(512, 512));
            }
        }
    }
}
