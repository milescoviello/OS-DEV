// class.js  --  object-oriented JavaScript, from scratch.  Run: js class.js
class Animal {
  constructor(name){ this.name = name; }
  speak(){ return this.name + " makes a sound"; }
}
class Dog extends Animal {
  constructor(name){ super(name); this.sound = "woof"; }
  speak(){ return super.speak() + " (" + this.sound + ")"; }
}
var d = new Dog("Rex");
print(d.speak());
print("name=" + d.name + " sound=" + d.sound);
// a little stack, with method chaining via `this`
class Stack {
  constructor(){ this.items = []; }
  push(x){ this.items.push(x); return this; }
  size(){ return this.items.length; }
  top(){ return this.items[this.size() - 1]; }
}
var st = new Stack().push(10).push(20).push(30);
print("stack size=" + st.size() + " top=" + st.top());
// three-level inheritance with super at each step
class A { who(){ return "A"; } }
class B extends A { who(){ return super.who() + "B"; } }
class C extends B { who(){ return super.who() + "C"; } }
print("chain=" + new C().who());
