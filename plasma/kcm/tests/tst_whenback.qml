// The settings page reads its lists again when the person comes back to it.
import QtQuick
import QtTest
import "../ui"

TestCase {
    name: "WhenBack"
    when: windowShown

    Component {
        id: windows
        Window { width: 100; height: 100; property int count: 0; WhenBack { onBack: parent.Window.window.count++ } }
    }
    Component { id: other; Window { width: 100; height: 100; transientParent: null } }

    function test_coming_back_is_said_once_and_opening_is_not_coming_back() {
        var page = createTemporaryObject(windows, null);
        page.visible = true;
        page.requestActivate();
        tryVerify(function () { return page.active; });
        compare(page.count, 0, "it has just opened");
        var browser = createTemporaryObject(other, null);
        for (var i = 1; i <= 2; i++) {
            browser.visible = true;
            browser.requestActivate();
            tryVerify(function () { return !page.active; });
            compare(page.count, i - 1);
            page.requestActivate();
            tryCompare(page, "count", i);
        }
    }
}
