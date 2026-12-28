// A link to the answer on the project's website that explains what stands beside it (#833). The page only names the
// answer; the Agent Link knows the address and has the desktop open it, so nothing here starts a program (ADR-0026).
// When the desktop cannot open it, the address is shown, so that the person can copy or type it.
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

ColumnLayout {
    id: more
    required property var settings
    required property string answer // a name on the list of the Agent Link's answers.rs
    property string text: "More information"
    property string about: ""       // what a screen reader says after the text
    property bool asked: false      // the address belongs to the link that was pressed last
    spacing: 0

    Kirigami.LinkButton {
        objectName: "answer-" + more.answer
        text: more.text
        Accessible.name: more.about === "" ? more.text : more.text + ": " + more.about
        onClicked: { more.settings.openAnswer(more.answer); more.asked = true; }
    }
    Kirigami.SelectableLabel {
        objectName: "address-" + more.answer
        Layout.fillWidth: true
        visible: more.asked && more.settings.answerAddress.endsWith("#" + more.answer)
        textFormat: Text.PlainText
        wrapMode: Text.WrapAnywhere
        text: "Your browser could not be opened. The page is " + more.settings.answerAddress
    }
}
