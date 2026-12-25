cat fruit.txt one.txt nofile.txt
cat
head -2 fruit.txt
head -c 9 fruit.txt
head -3 one.txt two.txt nofile.txt
head -99 one.txt
tail -2 fruit.txt
tail -c 5 one.txt
tail -1 one.txt two.txt
nl fruit.txt
tac two.txt
nl nofile.txt
sort fruit.txt
sort -r fruit.txt
sort -n -k 2 fruit.txt
sort -k2 -nr fruit.txt
sort -f fruit.txt
sort -fu fruit.txt
sort -u fruit.txt
sort -t , -k 3 -n fruit.txt
sort -k 3 fruit.txt
uniq fruit.txt
sort fruit.txt | uniq -c
sort fruit.txt | uniq -d
sort fruit.txt | uniq -u
cut -c1-5 fruit.txt
cut -c 1,3,5- fruit.txt
cut -d" " -f1,3 fruit.txt
cut -d, -f2 fruit.txt
cut -f 1 words.txt
cut fruit.txt
paste one.txt two.txt
paste -d: one.txt two.txt
fold -w7 fruit.txt
fold -5 one.txt
tr a-z A-Z fruit.txt
tr abc xy fruit.txt
tr -d aeiou fruit.txt
tr -s pr fruit.txt
tr a-c fruit.txt
echo squeeze   these | tr -s " "
sed s/a/A/ fruit.txt
sed "s/a/A/g" fruit.txt
sed 's/^\(.\)/&-/' fruit.txt
sed 's/[0-9][0-9]*/<&>/g' fruit.txt
sed 's|red|r/e/d|' fruit.txt
sed 's/BANANA/kiwi/gi' fruit.txt
sed 's/$/!/' one.txt
sed 's/x*/-/g' one.txt
sed -i s/apple/pear/ copy.txt
sed x one.txt
sed -i s/a/b/
sed s/a/b/ nofile.txt
grep an fruit.txt
grep -i BAN fruit.txt
grep -n red fruit.txt
grep -c red fruit.txt
grep -v red fruit.txt
grep -vc red fruit.txt
grep -l apple fruit.txt one.txt two.txt
grep -n apple fruit.txt one.txt
grep -o "[a-z]*rry" fruit.txt one.txt two.txt
grep -no a fruit.txt
grep -e fig -e date fruit.txt
grep -A1 -B 1 date fruit.txt
grep -C2 -n fig fruit.txt
grep -w red fruit.txt
grep -x fig one.txt fruit.txt
grep -q apple fruit.txt ; echo $?
grep -q nothing fruit.txt ; echo $?
grep nothing fruit.txt
grep "^a.*d$" fruit.txt
grep "[^a-z]" one.txt
grep -- -4 fruit.txt
grep pattern
grep x nofile.txt
cat fruit.txt | grep -l red
wc fruit.txt
wc -l fruit.txt one.txt
wc -wL fruit.txt
wc -q fruit.txt
cat fruit.txt | wc
wc
cmp one.txt two.txt ; echo $?
cmp one.txt one.txt ; echo $?
cmp one.txt nofile.txt ; echo $?
cmp one.txt
diff one.txt two.txt ; echo $?
diff one.txt one.txt ; echo $?
diff nofile.txt one.txt ; echo $?
comm one.txt two.txt
strings program.fs
strings one.txt two.txt
echo -n no newline
echo
echo -n
printf "%s is %d years\n" Ann 42 Bob 7
printf "%5d|%-5d|%05d|%x|%X|%o|%u|%c\n" 42 42 -42 255 255 8 -1 char
printf "a\tb\\n\x41\101\q %% %z\n"
printf "%s\n"
printf plain
printf "%10s|%-10s|\n" right left
seq 3
seq 2 5
seq 10 -3 1
seq -2 2
seq
seq 1 0 5
cat one.txt | xargs echo got
cat one.txt | xargs
echo tee me | tee t1.txt t2.txt
cat t1.txt t2.txt
sleep 0.2
sleep 1
base64 fruit.txt
base64 fruit.txt > code.txt
base64 -d code.txt plain.txt
cmp plain.txt fruit.txt
base64 -d code.txt
base64 nofile.txt
crc32 fruit.txt one.txt nofile.txt
hexdump one.txt
hexdump one.txt two.txt nofile.txt
file one.txt program.fs archive.zip picture.png nofile.txt
rot13 Hello, World
unhex 48656c6c6f zz 21
unbase64 SGVsbG8sIFdvcmxkIQ==
unmorse .... . .-.. .-.. --- / .-- ---
morse sos 1
rev stressed desserts
patch old.txt change.patch
cat old.txt
patch old.txt change.patch
patch
