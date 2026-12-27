// The table of where each method works (#456). Run with tests/run.sh.
import QtQuick
import QtTest
import "../ui/methods.js" as Methods

TestCase {
    name: "Methods"
    readonly property string policy: JSON.stringify({
        toml: 'context.login.methods = ["pin", "fingerprint", "face"]\ncontext.sudo.methods = ["pin"]\ncontext.unlock.methods = ["pin", "face"]\npin.min_length = 6\n',
        managed: ["context.sudo.methods"]
    })

    function test_a_managed_cell_shows_a_padlock_and_cannot_be_changed() {
        var sudo = Methods.table(policy).filter(function (r) { return r.context === "sudo"; })[0];
        compare(sudo.managed, true);
        compare(sudo.methods.pin, true);
        compare(sudo.methods.face, false);
        compare(Methods.toggled("", policy, "sudo", "face", true), "", "nothing is written for a managed cell");
    }

    function test_a_change_writes_only_the_users_layer() {
        var mine = "# my own\n[context.login]\nfactors = 1\n";
        var out = Methods.toggled(mine, policy, "unlock", "face", false);
        compare(out, '# my own\n[context.login]\nfactors = 1\n\n[context.unlock]\nmethods = ["pin"]\n');
        var again = Methods.toggled(out, policy, "login", "face", false);
        verify(again.indexOf('[context.login]\nmethods = ["pin", "fingerprint"]\nfactors = 1') >= 0, again);
        verify(again.indexOf("# my own") === 0, "the rest of the layer is kept");
    }

    function test_an_invalid_policy_answer_is_shown_and_nothing_is_written() {
        compare(Methods.table("null").length, 0);
        compare(Methods.table("not json").length, 0);
        compare(Methods.toggled("", "null", "login", "pin", false), "");
    }

    function test_the_table_lists_the_contexts_the_policy_names() {
        var t = Methods.table(policy);
        compare(t.map(function (r) { return r.context; }).join(","), "login,unlock,sudo");
        compare(t[0].methods.fingerprint, true);
    }

    function test_a_method_this_computer_does_not_have_is_not_offered() {
        compare(Methods.offered("null", "null").join(","), "pin");
        compare(Methods.offered("[]", "null").join(","), "pin,fingerprint");
        compare(Methods.offered("null", '{"has":false}').join(","), "pin,face");
    }

    function test_every_method_is_offered_until_the_agent_answered() {
        compare(Methods.offered("", "").join(","), "pin,fingerprint,face");
    }

    function test_a_method_that_is_not_offered_stays_as_it_was_in_the_policy() {
        compare(Methods.offered("[]", "null").indexOf("face"), -1);
        var out = Methods.toggled("", policy, "login", "fingerprint", false);
        compare(out, '[context.login]\nmethods = ["pin", "face"]\n');
    }

    function test_a_passkey_never_accepts_the_face_and_the_page_says_so() {
        var on = JSON.stringify({ toml: 'context.session.methods = ["pin", "fingerprint", "face"]\n', managed: [] });
        var off = JSON.stringify({ toml: 'context.session.methods = ["pin", "fingerprint"]\n', managed: [] });
        var all = ["pin", "fingerprint", "face"];
        verify(Methods.passkeyNote(on, all).indexOf("never accepts your face") > 0);
        compare(Methods.passkeyNote(off, all), "", "the face is off for passkeys");
        compare(Methods.passkeyNote(on, ["pin", "fingerprint"]), "", "no face column to explain");
        compare(Methods.passkeyNote("null", all), "");
    }

    function test_each_save_ending_has_its_own_words() {
        compare(Methods.saveResultText(""), "");
        compare(Methods.saveResultText("saving"), "Saving…");
        compare(Methods.saveResultText("saved"), "Saved.");
        verify(Methods.saveResultText("cancelled: ").indexOf("Nothing was changed") >= 0);
        verify(Methods.saveResultText("Unavailable").indexOf("did not answer") >= 0);
        verify(Methods.saveResultText("NoAnswer").indexOf("did not answer") >= 0);
        verify(Methods.saveResultText("InvalidPolicy").indexOf("not allowed by the policy") >= 0);
        verify(Methods.saveResultText("InvalidArgument").indexOf("Set a PIN first") === 0);
        verify(Methods.saveResultText("failure: ").indexOf("would leave") >= 0);
        compare(Methods.saveResultText("odd"), "The change was not saved (odd).");
    }

    function test_the_question_names_the_change_and_not_the_saving() {
        compare(Methods.question({ context: "sudo", method: "fingerprint", on: false }), "Turn off the fingerprint for sudo? Type your PIN to confirm.");
        compare(Methods.question({ context: "unlock", method: "face", on: true }), "Turn on the face for unlocking the screen? Type your PIN to confirm.");
        compare(Methods.question(null), "");
    }

    function test_a_method_that_stays_off_after_a_save_is_said() {
        var face = { context: "sudo", method: "face", on: true };
        compare(Methods.notInForce(face, policy), "This stays off: only the administrator of this computer can turn on the face for sudo.");
        compare(Methods.notInForce({ context: "unlock", method: "face", on: true }, policy), "", "it is on");
        compare(Methods.notInForce({ context: "sudo", method: "face", on: false }, policy), "", "it was turned off");
        compare(Methods.notInForce(null, policy), "");
    }

    function test_a_wrong_or_locked_pin_is_named_as_the_pin() {
        compare(Methods.saveResultText("failure: not-recognised"), "The PIN is not right. Nothing was changed.");
        verify(Methods.saveResultText("locked-out: ").indexOf("locked after too many wrong tries") >= 0);
    }
}
