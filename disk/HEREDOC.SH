# here-doc / here-string demo -- run it with:  source HEREDOC.SH
NAME=world
echo == here-string ==
cat <<< "hi $NAME"
echo == here-doc expanded ==
cat << EOF
line one
hello $NAME
EOF
echo == quoted delim is literal ==
cat << 'Q'
literal $NAME here
Q
echo == dash strips leading tabs ==
cat <<- END
	indented (tab gone)
END
echo == here-doc to a file ==
cat << D > /tmp/HD.TXT
saved A
saved B
D
cat /tmp/HD.TXT
echo == done ==
