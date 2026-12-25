print("Hello from from-scratch JavaScript!");
function fib(n){ return n<2 ? n : fib(n-1)+fib(n-2); }
var s="fib: "; for (var i=0;i<12;i++) s+=fib(i)+" "; print(s);
var a=[3,1,2]; a.push(4); print("array: len "+a.length+" = ["+a.join(",")+"]");
print("arrows: "+[1,2,3,4,5].map(x=>x*x).filter(x=>x>4).join(","));
var o={name:"OS-DEV", year:2026}; print(o.name+" "+o.year);
function fact(n){ return n<=1?1:n*fact(n-1); } print("6! = "+fact(6));
print("2^10 = "+(1<<10)+", 17%5 = "+(17%5));
class Money{ constructor(c){ this.c=c; } toString(){ return "$"+this.c; } }
print("toString: "+new Money(42));
var temp={valueOf:function(){return 20;}}; print("valueOf: "+(temp*2+5));
var dm="2026-06-18".match(/(?<y>\d+)-(?<mo>\d+)/); print("regex groups: "+dm.groups.y+"/"+dm.groups.mo);
print("json reviver: "+JSON.parse('{"n":21}',function(k,v){return typeof v=="number"?v*2:v;}).n);
