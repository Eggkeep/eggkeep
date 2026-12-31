#!/usr/bin/env bash
# Runs the settings page's Qt Quick tests without a screen: the words of the status section, the
# checks of the PIN section and the table of where each method works. Needs Qt 6's qmltestrunner
# and the QtTest QML module (Ubuntu: qt6-declarative-dev-tools, qml6-module-qttest).
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
runner=$(command -v qmltestrunner6 || command -v qmltestrunner || echo /usr/lib/qt6/bin/qmltestrunner)
[[ -x "$runner" ]] || { echo "qmltestrunner (Qt 6) not found: sudo apt install qt6-declarative-dev-tools qml6-module-qttest" >&2; exit 2; }
# Stand-ins for the Agent Link: the tests say when the Agent is there and what it answers.
link=$(mktemp -d); trap 'rm -rf "$link"' EXIT
module="$link/io/github/Eggkeep/AgentLink"; mkdir -p "$module"
printf '%s\n' 'module io.github.Eggkeep.AgentLink' 'AgentLink 1.0 AgentLink.qml' 'AgentSettings 1.0 AgentSettings.qml' 'LoginPage 1.0 LoginPage.qml' > "$module/qmldir"
printf 'import QtQuick\nQtObject { property bool reachable: false; function ping() {} }\n' > "$module/AgentLink.qml"
{ printf 'import QtQuick\nQtObject {\n    property int refreshed: 0\n    function refresh() { refreshed++; }\n    function hidePasskeys() {}\n    property bool cancelled: false\n    function cancel() { cancelled = true; }\n    property var calls: []\n    function enrolFace() { calls.push("enrolFace"); faceResult = "recording"; }\n    function deleteFace() { calls.push("deleteFace"); faceResult = "deleting"; }\n    function testFace() { calls.push("testFace"); faceResult = "testing"; }\n    function enrolFinger(finger) { calls.push("enrolFinger " + finger); fingerResult = "recording"; }\n    function deleteFinger(finger) { calls.push("deleteFinger " + finger); fingerResult = "deleting"; }\n    function reset() { calls.push("reset"); resetResult = "resetting"; }\n    function setPin(pin) { calls.push("setPin " + pin); pinResult = "running"; }\n    function changePin(old, pin) { calls.push("changePin " + old + " " + pin); pinResult = "running"; }\n    function openPage(name) { calls.push("openPage " + name); }\n    function openAnswer(name) { calls.push("openAnswer " + name); }\n    function testFinger() { calls.push("testFinger"); fingerResult = "testing"; }\n    property bool roundOpen: false\n    function finishRound() { calls.push("finishRound"); roundOpen = false; roundResult = ""; }\n    function showPasskeys() { calls.push("showPasskeys"); }\n    function wrongPinsSeen() { calls.push("wrongPinsSeen"); }\n    function openRound() { calls.push("openRound"); roundResult = "asking"; }\n    function setUserPolicyText(text) { calls.push("setUserPolicyText " + text); policyResult = "saving"; }\n    function endPinLock() { lockResult = "unlocking"; }\n'
  for name in roundResult statusJson pinJson rulesJson policyJson userPolicy error pinResult faceJson faceResult fingersJson websitesJson fingerResult fingerProgress resetResult lockResult policyResult passkeyFileJson passkeyFileResult passkeysJson passkeysResult answerAddress pageNotOpened; do
    echo "    property string $name: \"\""
  done
  echo '}'; } > "$module/AgentSettings.qml"
cat > "$module/LoginPage.qml" <<'QML'
import QtQuick
QtObject {
    property bool known: false
    property bool installed: false
    property bool enabled: false
    property bool wallpaper: false
    property string picture: ""
    property string pictureCopy: ""
    property int version: 0
    property string result: ""
    property var calls: []
    function refresh() { calls.push("refresh"); }
    function changeEnabled(on) { calls.push("changeEnabled " + on); result = "saving"; }
    function changeWallpaper(file) { calls.push("changeWallpaper " + file); result = "saving"; }
    function removeWallpaper() { calls.push("removeWallpaper"); result = "saving"; }
    function takePictureCopy() { calls.push("takePictureCopy"); result = "saving"; }
    function removePicture() { calls.push("removePicture"); result = "saving"; }
}
QML
QT_QPA_PLATFORM=offscreen "$runner" -import "$link" -input "$here/tests"
