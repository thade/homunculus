#!/bin/sh
# Drives the shell hook in an interactive zsh on a real pty: only there do the
# line editor, the history and job control exist. Skips without zsh or expect.
# HM names the binary (tests/pty.rs sets it); default is the debug build.
for tool in expect zsh; do
    command -v $tool >/dev/null 2>&1 || { echo "zsh_hook.sh: $tool not found, skipping"; exit 0; }
done
HM=${HM:-target/debug/hm}
HM_DIR=$(cd "$(dirname "$HM")" && pwd)
export HM_DIR
exec expect <<'EOF'
set timeout 10
proc need {pat} {
    expect {
        -ex $pat {}
        timeout { puts "\nzsh_hook.sh: timed out waiting for: $pat"; exit 1 }
        eof { puts "\nzsh_hook.sh: shell exited waiting for: $pat"; exit 1 }
    }
}
# Each proposal is in the environment, so its text is never typed. Commands
# print values, so what a `need` waits for is in no command line either.
proc proposal {name command} {
    global env
    set command [string map {\\ \\\\ \" \\\" \n \\n} $command]
    set env($name) "{\"command\":\"$command\",\"explanation\":\"\",\"warnings\":\[\"drawn\"\]}"
}
proposal RUN {echo sum=$((40+2)) bash=${BASH_VERSION:+yes}; exit 7}
proposal CD {cd /usr && export HM_T="hi!there"}
proposal SRC {. $HM_SRC}
proposal NOTE {cd /var # look; export HM_NOTE=ran}
proposal TAB {echo "wow!tab"=$((50+5))}
proposal MULTI "for i in 1 2; do\n  echo line=\$((i+60))\ndone"
proposal TRAP {echo up=$((70+7)); sleep 5}
# A file whose `typeset` must reach the session.
set env(HM_SRC) [exec mktemp]
exit -onexit {exec rm -f $env(HM_SRC)}
exec sh -c "echo 'typeset -A HM_MAP; HM_MAP=(k mapped)' > $env(HM_SRC)"
set env(PATH) "$env(HM_DIR):$env(PATH)"
set env(NO_COLOR) 1

# Runs hm on a proposal and answers the menu once it is up.
proc hm {name key} {
    send "HM_FAKE_PROPOSAL=\$$name hm what is *.nothing?\r"
    need "drawn"
    need "quit"
    send $key
}

spawn zsh -f -i
send "unsetopt prompt_sp; setopt banghist; PS1='rea''dy> '\r"
need "ready> "
send "eval \"\$(command hm --init zsh)\"\r"
need "ready> "

# An ordinary command runs under bash, and hm returns its exit code.
hm RUN y
need "running"
need "sum=42 bash=yes"
need "ready> "
send "echo code=\$((\$?+100))\r"
need "code=107"
need "ready> "
# It is in the history, after the hm line.
send "fc -ln -3 | grep -c 'BASH_VERSION'\r"
need "1"
need "ready> "

# cd and export reach the session, and a `!` in the command is not history.
hm CD y
need "ready> "
need "ready> "
send "echo at=\${PWD}: t=\$HM_T: \$options\[banghist\]\r"
need "at=/usr: t=hi!there: on"
need "ready> "

# What was shown as a comment is one, and the option is as it was after.
hm NOTE \r
need "ready> "
need "ready> "
send "echo at=\${PWD}: note=\$HM_NOTE: \$options\[interactivecomments\]\r"
need "at=/var: note=: off"
need "ready> "

# A `typeset` in a sourced file reaches the session too.
hm SRC y
need "ready> "
need "ready> "
send "echo map=\$HM_MAP\[k\]\r"
need "map=mapped"
need "ready> "

# Tab leaves the command at the prompt, not run, to be edited.
hm TAB "\t"
need "ready> "
need "wow!tab"
sleep 0.3
send "1\r"
need "wow!tab=551"
need "ready> "

# Line breaks survive the trip.
hm MULTI y
need "line=61"
need "line=62"
need "ready> "

# Ctrl-C ends the command and leaves the shell.
hm TRAP y
need "up=77"
sleep 0.3
send "\003"
need "ready> "
send "echo code=\$((\$?+1000))\r"
need "code=1130"
need "ready> "

# q does nothing, and -n still prints to a pipe.
hm RUN q
need "ready> "
send "HM_FAKE_PROPOSAL=\$TAB hm -n x | tr a-z A-Z\r"
need "WOW!TAB"
need "ready> "

send "exit\r"
expect eof
EOF
