#!/bin/sh
# Drives the shell hook in an interactive bash on a real pty, as zsh_hook.sh
# does in zsh. setup.sh says when it is skipped. HM names the binary (tests/pty.rs
# sets it); default is the debug build. HM_BASH names another bash to try.
HM_BASH=${HM_BASH:-bash}
set -- expect "$HM_BASH"
. "$(dirname "$0")/setup.sh"
HM=${HM:-target/debug/hm}
HM_DIR=$(cd "$(dirname "$HM")" && pwd)
export HM_DIR HM_BASH
exec expect <<'EOF'
set timeout 10
proc need {pat} {
    expect {
        -ex $pat {}
        timeout { puts "\nbash_hook.sh: timed out waiting for: $pat"; exit 1 }
        eof { puts "\nbash_hook.sh: shell exited waiting for: $pat"; exit 1 }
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
proposal EVAL {eval "$(echo export HM_E=evaluated)"}
proposal DECL {declare -x HM_D=declared}
proposal SNEAK {cd . ; arr=(1 2); i='arr[$(touch "$HOME/sneaked")]'; echo "$arr[$i]"}
proposal TAB {echo "wow!tab"=$((50+5))}
proposal QUOTES {echo "a\\b" 'c"d' `echo e` $((60+1))}
proposal MULTI "for i in 1 2; do\n  echo line=\$((i+60))\ndone"
proposal PAIR "echo one=\$((10+1))\necho two=\$((20+2))"
proposal FAIL {echo try=$((60+6)); [ -e "$HOME/mark" ] || { touch "$HOME/mark"; false || exit 3; }}
proposal BADCD {cd /nonexistent}
proposal BLANK "\n"
proposal ALIAS {hmhi there}
proposal OWN {hmhi x && hmfn 40}
proposal NOTOWN {hm-no-such x}
proposal TRAP {echo up=$((70+7)); sleep 5}
# The model names the gaps in any order, with and without the brackets.
set env(GAP) {{"command":"echo \"a=<file name>\" '<n>' end","explanation":"","warnings":["drawn"],"placeholders":["<n>","file name"]}}
# A file whose `declare` must reach the session.
set env(HM_SRC) [exec mktemp]
# A home of its own: hm writes down what ran.
set env(HOME) [exec mktemp -d]
exit -onexit {exec rm -rf $env(HM_SRC) $env(HOME)}
exec sh -c "echo 'declare -a HM_ARR; HM_ARR=(x mapped)' > $env(HM_SRC)"
set env(PATH) "$env(HM_DIR):$env(PATH)"
set env(NO_COLOR) 1
set env(TERM) xterm
set env(HISTCONTROL) ignoreboth

# Runs hm on a proposal and answers the menu once it is up.
proc hm {name key {request "what is this"}} {
    send "HM_FAKE_PROPOSAL=\$$name hm $request\r"
    need "drawn"
    need "quit"
    send $key
}

# Tab, and then what a real terminal says when it is asked how it is.
proc tab {name} {
    hm $name "\t"
    need "ready> "
    need "\033\[5n"
    send "\033\[0n"
}

# What hm wrote down about the last step has each of these in it.
proc last {args} {
    global env
    set text [exec sh -c "cat $env(HOME)/.homunculus/sessions/*.jsonl | tail -n 1"]
    foreach want $args {
        if {[string first $want $text] < 0} {
            puts "\nbash_hook.sh: no $want in: $text"
            exit 1
        }
    }
}

spawn $env(HM_BASH) --noprofile --norc -i
send "PS1='rea''dy> '\r"
need "ready> "
send "PROMPT_COMMAND='was=\$?'; set -H; shopt -u interactive_comments\r"
need "ready> "
send "eval \"\$(command hm --init bash)\"\r"
need "ready> "

# A blank command is refused.
send "HM_FAKE_PROPOSAL=\$BLANK hm what is this\r"
need "the command is empty"
need "ready> "

# An ordinary command runs in a bash of its own, and hm returns its exit code.
hm RUN y
need "running"
need "sum=42 bash=yes"
need "exit 7"
send "\r"
need "ready> "
send "echo code=\$((\$?+100))\r"
need "code=107"
need "ready> "
# It is in the history, after the hm line, and each is there once.
send "history | grep -c 'BASH_VERS\[I\]ON'; history | grep -c '\[R\]UN hm'\r"
need "1"
need "1"
need "ready> "

# cd and export reach the session, and a `!` in the command is not history.
hm CD y
need "ready> "
last {"executed":"cd /usr && export HM_T} {"cwd":"/usr"} {"exit_code":0}
send "echo at=\${PWD}: t=\$HM_T: \$-:\r"
need "at=/usr: t=hi!there: "
need "H"
need "ready> "

# What `eval` and `declare` set is there after.
hm EVAL y
need "ready> "
hm DECL y
need "ready> "
send "echo \$HM_E=\$HM_D\r"
need "evaluated=declared"
need "ready> "

# This runs something in zsh, and only prints in bash.
hm SNEAK \r
need "ready> "
send "ls \$HOME/sneaked\r"
need "No such file"
need "ready> "

# What was shown as a comment is one, and the option is as it was after.
hm NOTE \r
need "ready> "
send "echo at=\${PWD}: note=\$HM_NOTE: \$(shopt interactive_comments)\r"
need "at=/var: note=: interactive_comments"
need "off"
need "ready> "

# A `declare` in a sourced file reaches the session too.
hm SRC y
need "ready> "
send "echo arr=\${HM_ARR\[1\]}\r"
need "arr=mapped"
need "ready> "

# Tab leaves the command at the prompt, not run, to be edited.
tab TAB
need "wow!tab"
sleep 0.3
send "1\r"
need "wow!tab=551"
need "ready> "
last {"action":"prompt"} {"executed":"echo \"wow!tab\"=$((50+5))1"} {"exit_code":0} {"tier":"read"}
# In vi mode too, and with all that readline would take for its own.
send "set -o vi\r"
need "ready> "
tab QUOTES
need {$((60+1))}
sleep 0.3
send "\r"
need {a\b c"d e 61}
need "ready> "
send "set -o emacs\r"
need "ready> "

# The cursor is after the first gap, in both modes.
foreach mode {vi emacs} {
    send "set -o $mode\r"
    need "ready> "
    tab GAP
    need "'<n>' end"
    sleep 0.3
    send "X\r"
    need "ready> "
    last {"executed":"echo \"a=<file name>X\" '<n>' end"} {"exit_code":0}
}
tab GAP
need "'<n>' end"
sleep 0.3
send "\177\177\177\177\177\177\177\177\177\177\1777\r"
need "ready> "
last {"executed":"echo \"a=7\" '<n>' end"}

# Given up at the prompt, or changed for something else: not known to have
# run, so there is nothing to follow up on.
tab TAB
need "wow!tab"
sleep 0.3
send "\025true echo\r"
need "ready> "
last {"executed":null}
send "hm -c more\r"
need "does not know"
need "ready> "
tab TAB
need "wow!tab"
sleep 0.3
send "\003"
need "ready> "
send "echo after=\$((90+9))\r"
need "after=99"
need "ready> "
last {"executed":null}

# Several lines are entered one by one, and are one step all the same.
tab MULTI
need "done"
sleep 0.3
send "\r"
need "line=61"
need "line=62"
need "ready> "
last {"executed":"for i in 1 2; do} {done"} {"exit_code":0}
tab PAIR
need "echo two"
sleep 0.3
send "\r"
need "one=11"
need "two=22"
need "ready> "
last {"executed":"echo one=$((10+1))\necho two=$((20+2))"} {"exit_code":0}

# With the last one changed, what ran is not known.
tab PAIR
need "echo two"
sleep 0.3
send "1\r"
need "two=221"
need "ready> "
last {"executed":null}

# PROMPT_COMMAND is as it was, and what is in it sees the exit code.
send "echo \"pc=\[\$PROMPT_COMMAND\]\"\r"
need {pc=[was=$?]}
need "ready> "
hm BADCD y
need "No such file"
need "ready> "
last {"executed":"cd /nonexistent"} {"exit_code":1}
send "echo was=\$((was+100))\r"
need "was=101"
need "ready> "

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

# Ctrl-C ends the command and leaves the shell. bash gives the function up as
# well, so nothing is asked.
hm TRAP y
need "up=77"
sleep 0.3
send "\003"
need "ready> "
send "hm --fix\r"
need "was stopped"
need "ready> "
# Loading the hook again does not lose the steps, and a new shell has none.
send "eval \"\$(command hm --init bash)\"; hm --fix\r"
need "was stopped"
need "ready> "
send "\$HM_BASH -c 'eval \"\$(command hm --init bash)\"; hm --fix'\r"
need "not run anything"
need "ready> "

# An alias is known, rated by what it stands for, and run in this shell. What
# it stands for is written down nowhere.
send "alias hmhi='echo hi=\$((30+3)) hunter2'; hmfn() { HM_F=\$((\$1+4)); }\r"
need "ready> "
send "HM_FAKE_PROPOSAL=\$ALIAS hm what is this\r"
expect {
    -ex "not found" { puts "\nbash_hook.sh: an alias was not known"; exit 1 }
    -ex "drawn" {}
    timeout { puts "\nbash_hook.sh: no menu for an alias"; exit 1 }
}
need "quit"
send "\r"
need "hi=33 hunter2 there"
need "ready> "
last {"executed":"hmhi there"} {"exit_code":0}
if {![catch {exec grep -r hunter2 $env(HOME)/.homunculus}]} {
    puts "\nbash_hook.sh: hm wrote down what an alias stands for"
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
