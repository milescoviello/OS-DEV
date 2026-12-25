: square dup * ;
: count 10 0 do i square . loop ;
count cr
5 square .
 variable x 42 x ! x @ .
: test 3 > if ." big" else ." small" then ;
 5 test 1 test cr
