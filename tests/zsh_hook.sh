#!/bin/sh
# Drives the shell hook in an interactive zsh on a real pty: only there do the
# line editor, the history and job control exist. setup.sh says when it is skipped.
# HM names the binary (tests/pty.rs sets it); default is the debug build.
set -- expect zsh
. "$(dirname "$0")/setup.sh"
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
proposal HERE {cd "$PWD"}
proposal SRC {. $HM_SRC}
proposal NOTE {cd /var # look; export HM_NOTE=ran}
proposal EVAL {eval "$(echo export HM_E=evaluated)"}
proposal DECL {declare -x HM_D=declared}
proposal SNEAK {cd . ; arr=(1 2); i='arr[$(touch "$HOME/sneaked")]'; echo "$arr[$i]"}
proposal TAB {echo "wow!tab"=$((50+5))}
proposal MULTI "for i in 1 2; do\n  echo line=\$((i+60))\ndone"
proposal FAIL {echo try=$((60+6)); [ -e "$HOME/mark" ] || { touch "$HOME/mark"; false || exit 3; }}
proposal SLOW {echo slow=$((80+8)); sleep 1; exit 4}
proposal ASK {ls | grep nothing-like-it}
proposal BADCD {cd /nonexistent}
proposal BLANK "\n"
proposal GAP {echo "é[<file name>]" <n>}
proposal ALIAS {hmhi there}
proposal OWN {hmhi x && hmfn 40}
proposal NOTOWN {hm-no-such x}
proposal TRAP {echo up=$((70+7)); sleep 5}
# The model names the gaps in any order, with and without the brackets.
set env(GAP) {{"command":"echo \"a=<file name>\" '<n>' end","explanation":"","warnings":["drawn"],"placeholders":["<n>","file name"]}}
# A file whose `typeset` must reach the session.
set env(HM_SRC) [exec mktemp]
# A home of its own: hm writes down what ran.
set env(HOME) [exec mktemp -d]
exit -onexit {exec rm -rf $env(HM_SRC) $env(HOME)}
exec sh -c "echo 'typeset -A HM_MAP; HM_MAP=(k mapped)' > $env(HM_SRC)"
set env(PATH) "$env(HM_DIR):$env(PATH)"
set env(NO_COLOR) 1

# Runs hm on a proposal and answers the menu once it is up.
proc hm {name key {request "what is *.nothing?"}} {
    send "HM_FAKE_PROPOSAL=\$$name hm $request\r"
    need "drawn"
    need "quit"
    send $key
}

# What hm wrote down about the last step has each of these in it.
proc last {args} {
    global env
    set text [exec sh -c "cat $env(HOME)/.homunculus/sessions/*.jsonl | tail -n 1"]
    foreach want $args {
        if {[string first $want $text] < 0} {
            puts "\nzsh_hook.sh: no $want in: $text"
            exit 1
        }
    }
}

spawn zsh -f -i
send "unsetopt prompt_sp; setopt banghist; PS1='rea''dy> '\r"
need "ready> "
send "eval \"\$(command hm --init zsh)\"\r"
need "ready> "

# A blank command is refused: the line with hm's own words is not run for it.
send "HM_FAKE_PROPOSAL=\$BLANK hm what is this\r"
need "the command is empty"
need "ready> "
send "echo blank=\$((\$?+200))\r"
need "blank=201"
need "ready> "

# An ordinary command runs under bash, and hm returns its exit code.
hm RUN y
need "running"
need "sum=42 bash=yes"
need "exit 7"
send "\r"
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
last {"executed":"cd /usr && export HM_T} {"cwd":"/usr"} {"exit_code":0}
hm TAB q "-c and then"
need "ready> "
send "echo at=\${PWD}: t=\$HM_T: \$options\[banghist\]\r"
need "at=/usr: t=hi!there: on"
need "ready> "

# The stricter tier for a command run by zsh survives the exit report.
hm HERE y
need "ready> "
need "ready> "
last {"tier":"write-wide"} {"exit_code":0}

# What `eval` and `declare` set is there after.
hm EVAL y
need "ready> "
need "ready> "
hm DECL y
need "ready> "
need "ready> "
send "echo \$HM_E=\$HM_D\r"
need "evaluated=declared"
need "ready> "

# To bash this only prints. zsh would run the `touch`, and it is what would run
# it, so Enter is not enough.
hm SNEAK \r
need "needs y to run"
send "q"
need "ready> "
send "ls \$HOME/sneaked; echo code=\$((\$?+100))\r"
need "No such file"
need "ready> "

# What was shown as a comment is one, and the option is as it was after.
hm NOTE y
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
last {"action":"prompt"} {"executed":"echo \"wow!tab\"=$((50+5))1"} {"exit_code":0} {"tier":"read"}

# The first gap is selected there. What is typed takes its place, also if it
# comes with the Enter, and so does what is pasted.
foreach {keys got} {
    "4" "a=4" "42" "a=42" "\1777" "a=7" "\033\[200~x y\033\[201~" "a=x y"
    "\033\[DX" "a=<file nameX>" "\027\0278" "8"
} {
    hm GAP \r
    need "'<n>' end"
    sleep 0.3
    send "$keys\r"
    need "ready> "
    last "\"executed\":\"echo \\\"$got\\\" '<n>' end\"" {"exit_code":0}
}
# Past the first key it is a line like any other.
hm GAP "\t"
need "'<n>' end"
sleep 0.3
send "4"
sleep 0.2
send "\0055\r"
need "ready> "
last {"executed":"echo \"a=4\" '<n>' end5"}
# An older hook is not told where it is.
send "HM_FAKE_PROPOSAL=\$GAP HM_SESSION=1-old-1 HM_HOOK_FD=3 HM_HOOK_SHELL=zsh command hm x 3>\$HOME/old\r"
need "quit"
send "\t"
need "ready> "
send "head -n 1 \$HOME/old | tr a-z A-Z\r"
expect {
    -re {PROMPT [0-9A-F]+\r} {}
    timeout { puts "\nzsh_hook.sh: an older hook got more than it knows"; exit 1 }
}
need "ready> "

# Given up at the prompt, or changed for something else: not known to have
# run, so there is nothing to follow up on.
hm TAB "\t"
need "wow!tab"
sleep 0.3
send "\025true echo\r"
need "ready> "
last {"executed":null}
send "hm -c more\r"
need "does not know"
need "ready> "
hm TAB "\t"
need "wow!tab"
sleep 0.3
send "\003"
need "ready> "
send "echo after=\$((90+9))\r"
need "after=99"
need "ready> "
last {"executed":null}

# A failure asks what to do. f gets another command, which is a step too, and
# its exit code is the one that counts.
hm FAIL y "try it"
need "try=66"
need "exit 3"
send "f"
need "drawn"
need "quit"
last {"request":"try it"} {"exit_code":3}
send "y"
need "try=66"
need "ready> "
send "echo code=\$((\$?+100))\r"
need "code=100"
need "ready> "
last {"request":"try it"} {"exit_code":0}

# Tab puts it at the prompt, and the exit code is still the failed one's.
send "rm \$HOME/mark\r"
need "ready> "
hm FAIL y
need "exit 3"
send "\t"
# The line is wider than the terminal, so its start is not on screen.
need "exit 3; }"
sleep 0.3
send "\025echo code=\$((\$?+100))\r"
need "code=103"
need "ready> "

# hm --fix does the same later, and not when nothing failed.
send "rm \$HOME/mark\r"
need "ready> "
hm FAIL y "try this"
need "exit 3"
send "\r"
need "ready> "
hm FAIL y --fix
need "try=66"
need "ready> "
last {"request":"try this"} {"exit_code":0}
send "hm --fix\r"
need "did not fail"
need "ready> "

# `grep` finding nothing is an answer: nothing is asked.
hm ASK \r
need "ready> "
send "echo code=\$((\$?+100))\r"
need "code=101"
need "ready> "

# Nor when the user has typed on: that line is for the shell, whole.
hm SLOW y
need "slow=88"
send "echo typed=\$((\$?+100))\r"
need "typed=104"
need "ready> "
hm SLOW y
need "slow=88"
send "echo half="
sleep 2
send "\$((\$?+100))\r"
need "half=104"
need "ready> "

# A failed cd is written down, and does not ask.
hm BADCD y
need "ready> "
need "ready> "
last {"executed":"cd /nonexistent"} {"exit_code":1}

# -c is about the folder the last command ran in.
hm ASK \r
need "ready> "
send "cd /\r"
need "ready> "
send "hm -c more\r"
need "another folder"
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
send "hm --fix\r"
need "was stopped"
need "ready> "
# Loading the hook again does not lose the steps, and a new shell has none.
send "eval \"\$(command hm --init zsh)\"; hm --fix\r"
need "was stopped"
need "ready> "
send "zsh -f -c 'eval \"\$(command hm --init zsh)\"; hm --fix'\r"
need "not run anything"
need "ready> "

# An alias is known, rated by what it stands for, and run in this shell. What
# it stands for is written down nowhere.
send "alias hmhi='echo hi=\$((30+3)) hunter2'; hmfn() { HM_F=\$((\$1+4)); }\r"
need "ready> "
send "HM_FAKE_PROPOSAL=\$ALIAS hm what is this\r"
expect {
    -ex "not found" { puts "\nzsh_hook.sh: an alias was not known"; exit 1 }
    -ex "drawn" {}
    timeout { puts "\nzsh_hook.sh: no menu for an alias"; exit 1 }
}
need "quit"
send "\r"
need "hi=33 hunter2 there"
need "ready> "
last {"executed":"hmhi there"} {"exit_code":0}
if {![catch {exec grep -r hunter2 $env(HOME)/.homunculus}]} {
    puts "\nzsh_hook.sh: hm wrote down what an alias stands for"
    exit 1
}
# A function can do anything, and what it sets stays.
send "HM_FAKE_PROPOSAL=\$OWN hm what is this\r"
need "runs your function `hmfn`"
need "quit"
send "y"
need "hi=33"
need "ready> "
send "echo f=\$HM_F\r"
need "f=44"
need "ready> "
send "HM_FAKE_PROPOSAL=\$NOTOWN hm what is this\r"
need "so this is likely to fail"
need "quit"
send "q"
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
