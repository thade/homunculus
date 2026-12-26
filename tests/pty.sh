#!/bin/sh
# Drives the menu on a real pty and checks the terminal comes back sane.
# tty.rs is the only code that can leave a shell unusable, and cargo test has
# no pty, so this runs under expect. setup.sh says when it is skipped.
# HM names the binary (tests/pty.rs sets it); default is the debug build.
set -- expect
. "$(dirname "$0")/setup.sh"
HM=${HM:-target/debug/hm}
export HM
exec expect <<'EOF'
set hm $env(HM)
set timeout 20
# expect's default on timeout is to carry on silently; we want a failure.
proc need {pat} {
    expect {
        -ex $pat {}
        timeout { puts "\npty.sh: timed out waiting for: $pat"; exit 1 }
        eof { puts "\npty.sh: shell exited waiting for: $pat"; exit 1 }
    }
}
# The proposals reach hm through the shell's environment, so their text is
# never typed and echoed: a `need` on it passes only when hm drew it.
set env(FAKE) {{"command":"echo PTYOK","explanation":"prints a marker","warnings":["a warning"]}}
set fake {HM_FAKE_PROPOSAL="$FAKE"}
# A command with a control character in it, for the raw-or-escaped split.
set env(CTL) {{"command":"echo CTL\u001b[2KEND","explanation":"","warnings":[]}}
set ctl {HM_FAKE_PROPOSAL="$CTL"}
# Thirty lines, for the fold: FIRST_LINE, 28 steps, LAST_LINE.
set mid {}
for {set i 2} {$i < 30} {incr i} { append mid "echo step $i\\n" }
set env(TALL) "{\"command\":\"echo FIRST_LINE\\n${mid}echo LAST_LINE\",\"explanation\":\"\",\"warnings\":\[\]}"
set tall {HM_FAKE_PROPOSAL="$TALL"}
# The same with a write in the middle, that the fold hides.
set env(HID) "{\"command\":\"echo FIRST_LINE\\n${mid}echo x > /nonexistent/x\\n${mid}echo RAN_\$((3-2))\",\"explanation\":\"\",\"warnings\":\[\]}"
set hid {HM_FAKE_PROPOSAL="$HID"}
# A command that handles Ctrl-C itself and carries on.
set env(TRAP) {{"command":"trap 'echo GOT_INT' INT; echo READY; sleep 5; exit 7","explanation":"","warnings":["a warning"]}}
set trap {HM_FAKE_PROPOSAL="$TRAP"}
# Fails the first time.
set env(FAIL) {{"command":"if [ -e \"$HOME/mark\" ]; then echo FIXED; else touch \"$HOME/mark\"; exit 3; fi","explanation":"","warnings":["a warning"]}}
set fail {HM_FAKE_PROPOSAL="$FAIL"}
# One of each tier. The write could not succeed if it did run.
set env(READ) {{"command":"echo READ_$((3-2))","explanation":"","warnings":[]}}
set read {HM_FAKE_PROPOSAL="$READ"}
set env(WRITE) {{"command":"echo x > /nonexistent/x","explanation":"","warnings":[]}}
set write {HM_FAKE_PROPOSAL="$WRITE"}
set env(DANGER) {{"command":"sudo -n true","explanation":"","warnings":[]}}
set danger {HM_FAKE_PROPOSAL="$DANGER"}
# The temp config for the prompt case; removed however the script ends.
set cfg [exec mktemp]
# A home of its own: hm writes down what ran.
set env(HOME) [exec mktemp -d]
exit -onexit {exec rm -rf $cfg $env(HOME)}

spawn sh
need "$ "
# A size, so the menu folds to it; expect gives the pty none.
send "stty rows 24 cols 80\r"
need "$ "

# Menu shows the proposal; ? explains; q quits. Syncs on proposal content
# only, never on layout, so the look can change without touching this.
send "$fake $hm say hi\r"
need "thinking"
need "a warning"
send "?"
need "prints a marker"
send "q"
need "$ "

# The shell still echoes: raw mode was restored.
send "stty -a | grep -q ' echo ' && echo ECHO_RESTORED\r"
need "ECHO_RESTORED"

# y runs the command on the inherited terminal.
send "$fake $hm say hi\r"
need "a warning"
send "y"
need "running"
need "PTYOK"
need "$ "
send "stty -a | grep -q ' echo ' && echo ECHO_RESTORED_2\r"
need "ECHO_RESTORED_2"

# A command taller than the terminal: the first line, the counted fold and
# the last line are drawn in that order, the badge says how long it is, and
# the menu still takes keys.
send "$tall $hm say hi\r"
need "FIRST_LINE"
need "more lines"
need "LAST_LINE"
need "30 lines"
send "q"
need "$ "
# It does not run from there. The run key shows all of it, and then runs it.
send "$hid $hm say hi\r"
need "FIRST_LINE"
need "more lines"
need "show all"
send "y"
need "writes `/nonexistent/x`"
send "\r"
need "needs y"
send "y"
need "running"
need "RAN_1"
need "$ "

# A y typed before the menu is up does not answer it: ? still gets its
# explanation, which it could not if the command had run.
send "sleep 1; $fake $hm say hi\r"
sleep 0.3
send "y"
need "a warning"
send "?"
need "prints a marker"
send "q"
need "$ "

# The menu reads the terminal, not stdin, so a pipe into hm is fine.
send "echo data | $fake $hm say hi\r"
need "a warning"
send "?"
need "prints a marker"
send "q"
need "$ "

# Ctrl-C goes to the command, and hm outlives it to pass on its exit code.
send "$trap $hm say hi; echo EXIT=\$?\r"
need "a warning"
send "y"
need "READY"
# Let the sleep start, so that Ctrl-C ends it rather than coming before it.
sleep 0.3
send "\003"
need "GOT_INT"
need "exit 7"
send "\r"
need "EXIT=7"
need "$ "

# Without the hook the same goes on here: a failure asks, and f runs another.
send "$fail $hm try it; echo EXIT=\$?\r"
need "a warning"
send "y"
need "exit 3"
send "f"
need "a warning"
send "y"
need "FIXED"
need "EXIT=0"
need "$ "
# And -c knows of it in this terminal, by the command that is asked about.
send "$read $hm -c and then\r"
need "after: try it"
need "read-only"
send "q"
need "$ "
# Not in a pipe, where nobody may be there to answer.
send "rm -f \$HOME/mark; $fail $hm try it | cat; echo EXIT=end\r"
need "a warning"
send "y"
need "EXIT=end"
need "$ "

# Each tier has its key. Enter runs what only reads, and y works as well.
send "$read $hm say hi\r"
need "read-only"
send "\r"
need "READ_1"
need "$ "
# Enter does not run a write, and the badge says what it writes.
send "$write $hm say hi\r"
need "writes `/nonexistent/x`"
send "\r"
need "needs y"
send "q"
need "$ "
# The worst takes the word: y and a wrong answer do not run it.
send "$danger $hm say hi\r"
need "runs as root"
send "y"
need "type yes to run"
send "y\r"
need "not run"
send "q"
need "$ "
# --ro refuses what may write, at the menu and for scripts, and lets reads by.
send "$write $hm --ro say hi; echo RO=\$?\r"
need "may do more than read"
need "RO=1"
need "$ "
send "$write $hm --ro -n say hi 2>/dev/null; echo RO=\$?\r"
need "RO=1"
need "$ "
send "$read $hm --ro -n say hi | cat; echo RO=\$?\r"
need "RO=0"
need "$ "

# confirm = "prompt": a read-only command goes straight to the prompt, shown in
# full even when taller than the terminal; a write still asks first. The command
# goes to the clipboard without a hook, so PATH holds no clipboard tool: the
# fallback prints it instead, and the developer's clipboard is left alone.
exec sh -c "echo 'confirm = \"prompt\"' > $cfg"
send "PATH=/nonexistent HM_CONFIG=$cfg $tall $hm say hi\r"
need "FIRST_LINE"
need "step 15"
need "LAST_LINE"
need "scroll up for the first"
need "no clipboard tool"
need "$ "
send "PATH=/nonexistent HM_CONFIG=$cfg $write $hm say hi\r"
need "writes `/nonexistent/x`"
send "\r"
need "needs y for the prompt"
send "y"
need "no clipboard tool"
need "$ "
send "stty -a | grep -q ' echo ' && echo ECHO_RESTORED_3\r"
need "ECHO_RESTORED_3"

# -n at the terminal shows a control character as an escape, with a note;
# -n into a pipe hands over the exact bytes (cat -v draws ESC as ^[).
send "$ctl $hm -n say hi\r"
need "CTL\\u\{1b\}\[2KEND"
need "not exact"
need "$ "
send "$ctl $hm -n say hi | cat -v\r"
need "CTL^\[\[2KEND"
need "$ "

# A command that no shell can run is refused before it is written down.
send "HM_FAKE_PROPOSAL='{\"command\":\"ls \\u0000 x\",\"explanation\":\"\"}' $hm say nul\r"
need "NUL character"
need "$ "
send "grep -c 'say nul' \$HOME/.homunculus/sessions/*.jsonl; echo NONE=\$?\r"
need "NONE=1"
need "$ "

# A program that is not here is pointed out, with -n too, whose stdout is still
# the command and nothing else.
send "HM_FAKE_PROPOSAL='{\"command\":\"echo x | hm-no-such\",\"explanation\":\"\"}' $hm say gone\r"
need "was not found here"
send "q"
need "$ "
send "HM_FAKE_PROPOSAL='{\"command\":\"hm-no-such\",\"explanation\":\"\"}' $hm -n say gone | tr a-z A-Z\r"
expect {
    -re {was not found here.*HM-NO-SUCH|HM-NO-SUCH.*was not found here} {}
    timeout { puts "\npty.sh: timed out waiting for the -n warning"; exit 1 }
}
need "$ "

# With no proposal given it asks the provider, which for these tests is not
# there, and there is no key to send it. See setup.sh.
send "$hm -n say hi; echo OFFLINE=\$?\r"
need "127.0.0.1:9"
need "OFFLINE=1"
need "$ "
send "env | grep -c '_KEY='\r"
need "0"
need "$ "

# A reader that has gone is no reason to panic, on either stream.
foreach args {{--config} {--init bash} {-n say hi} {}} {
    send "{ sleep 0.3; $fake $hm $args; echo PIPED=\$? >&2; } | true\r"
    need "PIPED=0"
    need "$ "
}
send "{ sleep 0.3; $hm -n x 2>&1; echo ERR=\$? >/dev/tty; } | true\r"
need "ERR=1"
need "$ "

# HM_CONFIG naming no file is an error, not the default provider.
send "HM_CONFIG=/nonexistent/hm.toml $fake $hm -n say hi\r"
need "names a missing file"
need "$ "

send "exit\r"
expect eof
EOF
