// One switch of the table of where each method works. It shows what the policy says, or what the person
// chose while that waits for the PIN or is being saved. A click breaks the binding of a Switch in Qt, so it is
// made again after each one: otherwise the switch would go on showing a change that was cancelled or refused
// (#774, case 2.7).
import QtQuick
import QtQuick.Controls as QQC2

QQC2.Switch {
    id: control
    property bool allowed: false   // what the policy in force says
    property bool waiting: false   // whether a change of this very switch waits or is being saved
    property bool chosen: false    // what that change would make it
    signal changed(bool on)

    function follow() { checked = Qt.binding(function () { return control.waiting ? control.chosen : control.allowed; }); }
    Component.onCompleted: follow()
    onToggled: { var on = checked; follow(); changed(on); }
}
