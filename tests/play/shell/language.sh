echo plain   words    here
echo "two  spaces" 'single $FOO' "double $FOO"
FOO=bar
set BAZ=a b c
echo $FOO ${FOO} ${FOO}x $FOOx "$FOO" '$FOO' \$FOO "\$FOO" "a\\b" "say \"hi\""
echo ${NOPE:-default} ${FOO:-default} ${FOO:+alt} [${NOPE:+alt}] ${#FOO} ${NEW:=made} $NEW
P=/usr/local/bin/tool.tar.gz
echo ${P#*/} ${P##*/} ${P%.*} ${P%%.*} ${P/local/LOCAL} ${P//l/L} ${FOO^} ${FOO^^} ${P:5} ${P:5:5} ${P: -3}
REF=FOO
echo ${!REF} $? $# "$@"
env
unset NEW
echo [$NEW] ~ ~/x a~b
echo $((1+2*3)) $(( (1+2)*3 )) $((2**10)) $((7/2)) $((-7%3)) $((1<<4|3)) $((5>3 && 2<1)) $((0x1F)) $((1?10:20))
N=5
((N++))
((N+=10))
echo $N $((N*2)) $((N>10))
((0)) || echo zero is false
((N==16)) && echo sixteen
true && echo yes || echo no
false && echo yes || echo no
false ; echo status $?
true ; echo status $?
nosuchthing "with words" ; echo status $?
echo a ; echo b;echo c
echo {a,b,c} x{1..5}y {01..03} {a..e} {5..1..2} {a,b}{1,2} ${FOO}{x,y} {single} {} a{,b}
echo *.txt
echo *.nothing "*.txt" ?.txt
echo $(echo inner) "$(echo a   b)" $(echo $(echo nested)) $(cat one.txt) end
X=$(echo captured)
echo $X
alias hi=echo hello
hi there
alias
alias hi
unalias hi
alias
alias nope
test 1 -eq 1 && echo eq
[ 2 -gt 1 -a 1 -lt 2 ] && echo both
[ a = b -o c = c ] && echo either
[ ! -z "text" ] && echo not empty
[ -f words.txt ] && echo is file
[ -d tmp ] && echo is dir
[ -d words.txt ] || echo not dir
[ -e nothing ] || echo missing
[ -s empty.txt ] || echo is empty
[ -n "" ] || echo n
test ; echo $?
if [ $N -gt 10 ]; then echo big; else echo small; fi
if false; then echo a; elif true; then echo b; else echo c; fi
if false; then echo a; elif false; then echo b; else echo c; fi
if true; then echo one; echo two; fi
if true; then echo missing end
if false echo; fi
for i in 1 2 3; do echo i=$i; done
for i in {a..c} $FOO *.txt; do echo item $i; done
for ((i=0;i<4;i++)); do echo c $i; done
for ((i=0;;i++)); do if [ $i -ge 3 ]; then break; fi; echo b $i; done
for i in 1 2 3 4; do if [ $i -eq 2 ]; then continue; fi; echo k $i; done
i=0; while [ $i -lt 3 ]; do echo w $i; ((i++)); done
until [ $i -le 0 ]; do echo u $i; ((i--)); done
for i in 1 2; do for j in x y; do echo $i$j; done; done
while read a b; do echo "[$a] [$b]"; done < pairs.txt
while read line; do echo "<$line>"; done < nofile.txt
for x in; do echo never; done
for x 1 2; do echo bad; done
for x in 1 2 echo bad; done
while true do; done
while true; echo; done
for w in apple banana kiwi 42 ""; do case $w in a*) echo starts a;; banana|kiwi) echo fruit $w;; [0-9]*) echo number;; *) echo other;; esac; done
case x in y) echo no
case x y) echo no;; esac
greet() { echo "hello $1 and $2 of $#: $@"; }
greet you me
f() { local v=inside; echo $v; return 3; echo never; }
v=outside
f ; echo $? $v
g() { if [ $1 -gt 0 ]; then echo $1; g $(($1-1)); fi; }
g 3
many() { echo $1 $5 $9; }
many a b c d e f g h i j k
one() { echo 1; }; two() { one; echo 2; }; two
echo first > out.txt
echo second >> out.txt
cat out.txt
cat < out.txt
cat <<< "a here string"
echo to nowhere >
wc -l < out.txt
cat one.txt | sort -r | head -3
echo one two three | wc -w
cat fruit.txt | grep a | sort -r | uniq > piped.txt
cat piped.txt
echo x | cat | cat
| echo leading
echo trailing |
cat << END
line $FOO
  indented $((1+1))
END
cat << 'END'
line $FOO
END
cat <<- END | sort
	b
	a
	END
echo after
set -x
echo traced "with quotes"
set +x
set -z
set nothing
export EXPORTED=yes
echo $EXPORTED
echo done # not a comment
source nested.sh || echo it failed
set +e
. nested.sh || true
set +e
source nofile.sh
echo the end
