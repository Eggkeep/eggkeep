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
        compare(Methods.withChange([], policy, "sudo", "face", true), [], "a managed cell takes no change");
        compare(Methods.changedLayer("", policy, [{ context: "sudo", method: "face", on: true }]), "", "and nothing is written for it");
    }

    function test_a_change_writes_only_the_users_layer() {
        var mine = "# my own\n[context.login]\nfactors = 1\n";
        var out = Methods.changedLayer(mine, policy, [{ context: "unlock", method: "face", on: false }]);
        compare(out, '# my own\n[context.login]\nfactors = 1\n\n[context.unlock]\nmethods = ["pin"]\n');
        var again = Methods.changedLayer(out, policy, [{ context: "login", method: "face", on: false }]);
        verify(again.indexOf('[context.login]\nmethods = ["pin", "fingerprint"]\nfactors = 1') >= 0, again);
        verify(again.indexOf("# my own") === 0, "the rest of the layer is kept");
    }

    function test_an_invalid_policy_answer_is_shown_and_nothing_is_written() {
        compare(Methods.table("null").length, 0);
        compare(Methods.table("not json").length, 0);
        compare(Methods.changedLayer("", "null", Methods.withChange([], "null", "login", "pin", false)), "");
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
        var out = Methods.changedLayer("", policy, [{ context: "login", method: "fingerprint", on: false }]);
        compare(out, '[context.login]\nmethods = ["pin", "face"]\n');
    }

    function test_a_passkey_never_accepts_the_face_and_the_page_says_so() {
        var on = JSON.stringify({ toml: 'context.session.methods = ["pin", "fingerprint", "face"]\n', managed: [] });
        var off = JSON.stringify({ toml: 'context.session.methods = ["pin", "fingerprint"]\n', managed: [] });
        var all = ["pin", "fingerprint", "face"];
        verify(Methods.passkeyNote(on, all).indexOf("never accepts your face") > 0);
        verify(Methods.passkeyNote(off, all).indexOf("never accepts your face") > 0, "the table says never, whatever the rule");
        compare(Methods.passkeyNote(on, ["pin", "fingerprint"]), "", "no face column to explain");
        compare(Methods.passkeyNote("null", all), "");
    }

    function test_each_save_ending_has_its_own_words() {
        compare(Methods.saveResultText(""), "");
        verify(Methods.saveResultText("saving").indexOf("in the window") > 0);
        compare(Methods.saveResultText("saved"), "Saved.");
        verify(Methods.saveResultText("cancelled: ").indexOf("Nothing was changed") >= 0);
        verify(Methods.saveResultText("Unavailable").indexOf("did not answer") >= 0);
        verify(Methods.saveResultText("NoAnswer").indexOf("did not answer") >= 0);
        verify(Methods.saveResultText("failure: timeout").indexOf("nobody answered") > 0);
        verify(Methods.saveResultText("InvalidPolicy").indexOf("not allowed by the policy") >= 0);
        verify(Methods.saveResultText("InvalidArgument").indexOf("Set a PIN first") === 0);
        compare(Methods.saveResultText("odd"), "The change was not saved (odd).");
    }

    function test_several_changes_are_one_text_for_one_pin() {
        var changes = Methods.withChange([], policy, "login", "face", false);
        changes = Methods.withChange(changes, policy, "login", "fingerprint", false);
        changes = Methods.withChange(changes, policy, "unlock", "fingerprint", true);
        compare(changes.length, 3);
        compare(Methods.changedLayer("", policy, changes), '[context.login]\nmethods = ["pin"]\n\n[context.unlock]\nmethods = ["pin", "fingerprint", "face"]\n');
        compare(Methods.withChange(changes, policy, "login", "face", true).length, 2, "back to what it was is no change");
    }

    function test_a_switch_is_offered_only_where_it_can_change_something() {
        var row = function (context, face) { return { context: context, managed: false, methods: { pin: true, fingerprint: false, face: face } }; };
        for (var on of [true, false]) compare(Methods.cell(row("session", on), "face"), "never", "a passkey takes no face");
        compare(Methods.cell(row("sudo", false), "face"), "admin", "a person's own layer cannot turn it on");
        compare(Methods.cell(row("sudo", true), "face"), "switch");
        for (var place of ["login", "unlock"]) compare(Methods.cell(row(place, false), "face"), "switch", place);
        for (var context of ["login", "unlock", "sudo", "session"]) for (var method of ["pin", "fingerprint"]) compare(Methods.cell(row(context, false), method), "switch");
    }

    function test_what_waits_is_named() {
        compare(Methods.waitingText([]), "");
        compare(Methods.waitingText([{ context: "sudo", method: "fingerprint", on: false }, { context: "unlock", method: "face", on: true }]),
            "Not applied yet: turn off the fingerprint for administrator tasks; turn on the face for unlocking the screen.");
    }

    function test_a_method_that_stays_off_after_a_save_is_said() {
        var face = { context: "sudo", method: "face", on: true };
        compare(Methods.notInForce([face], policy), "This stays off: only the administrator of this computer can turn on the face for administrator tasks.");
        compare(Methods.notInForce([{ context: "unlock", method: "face", on: true }], policy), "", "it is on");
        compare(Methods.notInForce([{ context: "sudo", method: "face", on: false }], policy), "", "it was turned off");
        compare(Methods.notInForce([], policy), "");
    }

    function test_the_face_for_sudo_is_explained_only_where_it_is_off_and_there_is_a_face() {
        var all = ["pin", "fingerprint", "face"];
        var on = JSON.stringify({ toml: 'context.sudo.methods = ["pin", "face"]\n', managed: ["context.sudo.methods"] });
        compare(Methods.explainsFaceForSudo(policy, all), true);
        compare(Methods.explainsFaceForSudo(policy, ["pin", "fingerprint"]), false, "no camera, nothing to explain");
        compare(Methods.explainsFaceForSudo(on, all), false, "it is allowed already");
        compare(Methods.explainsFaceForSudo("null", all), false);
        verify(Methods.faceForSudoText().indexOf("at their own risk") > 0);
        // The line has to work when it is copied into a terminal.
        verify(Methods.faceForSudoSteps().indexOf("printf '[context.sudo]\\nmethods = [\"pin\", \"fingerprint\", \"face\"]\\n' | sudo tee /etc/linuxhello/policy.d/50-sudo-face.toml") > 0);
    }

    // A right PIN that was not checked ended like this, and the page blamed the administrator (#830).
    function test_a_save_without_a_reason_blames_nobody() {
        for (var result of ["failure: ", "failure"]) {
            var said = Methods.saveResultText(result);
            verify(said.indexOf("does not know why") > 0, said);
            verify(!/policy|administrator|PIN/.test(said), said);
        }
    }

    function test_a_wrong_or_locked_pin_is_named_as_the_pin() {
        verify(Methods.saveResultText("locked-out: ").indexOf("locked or paused") > 0);
    }

    function test_the_overview_never_says_that_a_passkey_takes_the_face() {
        var all = JSON.stringify({ toml: "context.session.methods = [\"pin\", \"face\"]\ncontext.sudo.methods = [\"pin\"]", managed: [] });
        compare(Methods.worksFor(all, "face"), "Not allowed anywhere.");
        compare(Methods.worksFor(all, "pin"), "Allowed for: administrator tasks, passkeys in apps.");
        compare(Methods.worksFor("null", "pin"), "");
    }
}
