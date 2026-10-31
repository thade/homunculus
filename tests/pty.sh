#!/bin/sh
# Drives the menu on a real pty and checks the terminal comes back sane.
# tty.rs is the only code that can leave a shell unusable, and cargo test has
# no pty, so this runs under expect. Skips when expect is absent.
# HM names the binary (tests/pty.rs sets it); default is the debug build.
command -v expect >/dev/null 2>&1 || { echo "pty.sh: expect not found, skipping"; exit 0; }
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
set fake {HM_FAKE_PROPOSAL='{"command":"echo PTYOK","explanation":"prints a marker","warnings":["a warning"]}'}

spawn sh
need "$ "

# Menu shows the proposal; ? explains; q quits. Syncs on proposal content
# only, never on layout, so the look can change without touching this.
send "$fake $hm say hi\r"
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
need "PTYOK"
need "$ "
send "stty -a | grep -q ' echo ' && echo ECHO_RESTORED_2\r"
need "ECHO_RESTORED_2"

# confirm = "prompt": no keys, but the proposal is still drawn, warnings and
# all, and the binary returns to the shell on its own.
set cfg [exec mktemp]
exec sh -c "echo 'confirm = \"prompt\"' > $cfg"
send "HM_CONFIG=$cfg $fake $hm say hi\r"
need "a warning"
need "$ "
send "stty -a | grep -q ' echo ' && echo ECHO_RESTORED_3\r"
need "ECHO_RESTORED_3"
exec rm -f $cfg

send "exit\r"
expect eof
EOF
