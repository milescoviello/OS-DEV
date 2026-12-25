# OS-DEV shell scripting demo -- run it with:  source DEMO.SH
echo == OS-DEV shell scripting ==
OS=OS-DEV
echo variable OS is $OS  (bare NAME=value, sh-style)
echo arithmetic six times seven is $((6 * 7))
echo ternary the larger of 8 and 3 is $((8 > 3 ? 8 : 3))
echo command substitution says $(echo it-works)
alias say=echo
say aliases work too
greet() { echo hello $1 -- from a function; }
greet world
args() { echo function got $# args: $@; }
args alpha beta gamma
pos() { if test $1 -gt 0; then return 0; fi; return 1; }
pos 5 && echo return-value works: 5 is positive
grade() { if test $1 -ge 90; then echo A; elif test $1 -ge 80; then echo B; else echo C; fi; }
echo elif: 85 grades $(grade 85)
case red in red) echo case: matched red;; *) echo case: other;; esac
echo default param is ${MISSING:-a-fallback}
path=/usr/local/bin
echo basename ${path##*/} dirname ${path%/*} length ${#path}
echo substitute all slashes: ${path//\//-}
echo substring middle three: ${path:5:5}
echo assign-default: ${TMPDIR:=/tmp} then TMPDIR is now $TMPDIR
for n in 1 2 3; do echo for-loop n is $n; done
if test 10 -gt 3; then echo if-test ten is greater than three; fi
i=1
while test $i -le 3; do echo while-loop i is $i; i=$((i + 1)); done
for ((k=1; k<=3; k++)); do echo c-style-for k is $k; done
j=1
until test $j -gt 3; do echo until-loop j is $j; j=$((j + 1)); done
echo tilde: bare ~ expands to root and ~/docs to a path
set -x
echo this line is traced
set +x
((sq = 6 * 7)); echo arithmetic command: 6 times 7 is $sq
echo == demo complete -- type help for more ==
