// The page Login page: what it says and what each button asks for, with a stand-in for the Agent Link (tests/run.sh).
import QtQuick
import QtTest
import "../ui"
import "../ui/login.js" as Words

TestCase {
    id: test
    name: "Login"
    when: windowShown
    visible: true
    width: 700
    height: 900

    Component { id: sections; LoginSection { width: 600 } }
    Component { id: logins; QtObject {
        property bool known: true
        property bool installed: true
        property bool enabled: false
        property bool wallpaper: false
        property string picture: ""
        property string pictureCopy: ""
        property int version: 0
        property string result: ""
        property var calls: []
        function changeEnabled(on) { calls.push("changeEnabled " + on); result = "saving"; }
        function changeWallpaper(file) { calls.push("changeWallpaper " + file); result = "saving"; }
        function removeWallpaper() { calls.push("removeWallpaper"); result = "saving"; }
        function takePictureCopy() { calls.push("takePictureCopy"); result = "saving"; }
        function removePicture() { calls.push("removePicture"); result = "saving"; }
    } }

    function section(set) {
        var login = createTemporaryObject(logins, test, set || {});
        return createTemporaryObject(sections, test, { login: login });
    }

    function test_the_box_says_whether_it_is_on_and_offers_the_other() {
        compare(Words.state(false, false, false), null);
        compare(Words.offer(false, false, false), "");
        compare(Words.state(true, false, false).mood, "none");
        compare(Words.offer(true, false, false), "", "without the package nothing can be turned on");
        compare(Words.state(true, true, true).mood, "good");
        compare(Words.offer(true, true, true), "Turn off");
        compare(Words.offer(true, true, false), "Turn on");
    }

    function test_every_result_has_words() {
        compare(Words.told("", "on"), "");
        for (var change in Words.DONE) verify(Words.told("saved", change).indexOf("Done.") === 0);
        verify(Words.told("saved", "on").indexOf("next time the computer starts") > 0);
        for (var bad of ["NotAuthorised", "NotAPicture", "TooLarge", "NotReadable", "Failed", "Unavailable"]) verify(Words.told(bad, "on") !== "");
    }

    function test_a_change_waits_for_the_one_before() {
        var s = section({ wallpaper: true });
        s.turn(true);
        compare(s.login.calls, ["changeEnabled true"]);
        verify(!findChild(s, "choose-wallpaper").enabled);
        verify(!findChild(s, "remove-wallpaper").enabled);
        s.login.result = "saved";
        verify(findChild(s, "remove-wallpaper").enabled);
        findChild(s, "remove-wallpaper").clicked();
        compare(s.login.calls, ["changeEnabled true", "removeWallpaper"]);
    }

    function test_only_what_is_there_can_be_removed() {
        var s = section();
        verify(!findChild(s, "remove-wallpaper").visible);
        verify(!findChild(s, "remove-picture").visible);
        s.login.wallpaper = true;
        s.login.picture = "/somewhere/alex";
        verify(findChild(s, "remove-wallpaper").visible);
        findChild(s, "remove-picture").clicked();
        compare(s.login.calls, ["removePicture"]);
    }

    function test_without_the_login_screen_only_the_own_picture_is_offered() {
        var s = section({ installed: false });
        verify(!findChild(s, "view").visible);
        verify(!findChild(s, "choose-wallpaper").visible);
        verify(findChild(s, "choose-picture").visible);
    }

    function test_a_picture_goes_through_a_small_copy() {
        var s = section({ pictureCopy: "/tmp/eggkeep-test-picture.png" });
        s.takePicture(Qt.resolvedUrl("../../eggkeep-greeter/tests/pictures/alex"));
        tryCompare(s.login, "calls", ["takePictureCopy"]);
        s.login.result = "";
        s.takePicture(Qt.resolvedUrl("tst_login.qml"));
        tryCompare(s.login, "result", "NotAPicture");
    }
}
