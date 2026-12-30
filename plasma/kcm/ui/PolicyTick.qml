// One tick box of the table of where each method works: a box and not a switch, because a change waits for Apply. It shows what the policy says, or what the person
// chose while that waits for the PIN or is being saved. A click breaks the binding of a CheckBox in Qt, so it is
// made again after each one: otherwise the box would go on showing a change that was cancelled or refused
// (#774, case 2.7).
import QtQuick
import QtQuick.Controls as QQC2

QQC2.CheckBox {
    id: control
    property bool allowed: false   // what the policy in force says
    property bool waiting: false   // whether a change of this very box waits or is being saved
    property bool chosen: false    // what that change would make it
    signal changed(bool on)

    function follow() { checked = Qt.binding(function () { return control.waiting ? control.chosen : control.allowed; }); }
    Component.onCompleted: follow()
    onToggled: { var on = checked; follow(); changed(on); }
}
