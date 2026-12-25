use core::f64::consts;

use crate::heap::{Kind, ObjectId, ScopeId};
use crate::library::math;
use crate::machine::Machine;
use crate::names;
use crate::native::Native;
use crate::value::Value;
use crate::{Host, Stop, number};

type Natives = &'static [(&'static str, Native)];
type Numbers = &'static [(&'static str, f64)];

const FUNCTIONS: Natives = &[
    ("print", Native::Print),
    ("setTimeout", Native::SetTimer),
    ("setInterval", Native::SetTimer),
    ("requestAnimationFrame", Native::SetTimer),
    ("queueMicrotask", Native::SetTimer),
    ("clearTimeout", Native::ClearTimer),
    ("clearInterval", Native::ClearTimer),
    ("cancelAnimationFrame", Native::ClearTimer),
    ("parseInt", Native::ParseInt),
    ("parseFloat", Native::ParseFloat),
    ("isNaN", Native::Is(f64::is_nan)),
    ("isFinite", Native::Is(f64::is_finite)),
    ("encodeURI", Native::EncodeUri),
    ("encodeURIComponent", Native::EncodeUriComponent),
    ("decodeURI", Native::DecodeUri),
    ("decodeURIComponent", Native::DecodeUri),
    ("structuredClone", Native::StructuredClone),
    ("fetch", Native::Fetch),
];

const CONSOLE: Natives = &[
    ("log", Native::Print),
    ("warn", Native::Print),
    ("error", Native::Print),
    ("info", Native::Print),
    ("debug", Native::Print),
];

const DOCUMENT: Natives = &[
    ("write", Native::DocumentWrite),
    ("writeln", Native::DocumentWrite),
    ("getElementById", Native::ElementById),
    ("createElement", Native::CreateElement),
    ("querySelector", Native::QuerySelector),
    ("querySelectorAll", Native::QuerySelectorAll),
    ("getElementsByTagName", Native::QuerySelectorAll),
    ("getElementsByClassName", Native::ElementsByClass),
];

const STORAGE: Natives = &[
    ("getItem", Native::StoredItem),
    ("setItem", Native::StoreItem),
    ("removeItem", Native::RemoveItem),
    ("clear", Native::ClearItems),
];

const MATH: Natives = &[
    ("abs", Native::Math(f64::abs)),
    ("max", Native::Max),
    ("min", Native::Min),
    ("floor", Native::Math(number::floor)),
    ("ceil", Native::Math(number::ceil)),
    ("round", Native::Math(number::round)),
    ("trunc", Native::Math(number::trunc)),
    ("sqrt", Native::Math(number::sqrt)),
    ("pow", Native::MathOfTwo(number::pow)),
    ("sign", Native::Math(math::sign)),
    ("random", Native::Random),
    ("hypot", Native::Hypotenuse),
    ("log2", Native::Math(math::log2)),
    ("cbrt", Native::Math(number::cbrt)),
    ("clz32", Native::Math(math::leading_zeros)),
    ("imul", Native::MathOfTwo(math::multiply_int32)),
    ("log", Native::Math(number::ln)),
    ("exp", Native::Math(number::exp)),
    ("log10", Native::Math(math::log10)),
    ("sin", Native::Math(number::sin)),
    ("cos", Native::Math(number::cos)),
    ("tan", Native::Math(number::tan)),
    ("atan", Native::Math(number::atan)),
    ("atan2", Native::MathOfTwo(number::atan2)),
    ("asin", Native::Math(number::asin)),
    ("acos", Native::Math(number::acos)),
    ("sinh", Native::Math(number::sinh)),
    ("cosh", Native::Math(number::cosh)),
    ("tanh", Native::Math(number::tanh)),
];

const MATH_NUMBERS: Numbers = &[
    ("PI", consts::PI),
    ("E", consts::E),
    ("LN2", consts::LN_2),
    ("LN10", consts::LN_10),
    ("LOG2E", consts::LOG2_E),
    ("LOG10E", consts::LOG10_E),
    ("SQRT2", consts::SQRT_2),
    ("SQRT1_2", consts::FRAC_1_SQRT_2),
];

const OBJECT: Natives = &[
    ("keys", Native::ObjectKeys),
    ("values", Native::ObjectValues),
    ("entries", Native::ObjectEntries),
    ("assign", Native::ObjectAssign),
    ("fromEntries", Native::ObjectFromEntries),
    ("getOwnPropertyNames", Native::ObjectKeys),
    ("freeze", Native::ObjectFreeze),
    ("isFrozen", Native::ObjectIsFrozen),
    ("is", Native::ObjectIs),
    ("hasOwn", Native::ObjectHasOwn),
    ("defineProperty", Native::DefineProperty),
    ("defineProperties", Native::DefineProperties),
    ("getOwnPropertyDescriptor", Native::Descriptor),
    ("getOwnPropertyDescriptors", Native::Descriptors),
    ("create", Native::ObjectCreate),
    ("getPrototypeOf", Native::Prototype),
    ("setPrototypeOf", Native::SetPrototype),
];

const REFLECT: Natives = &[
    ("get", Native::ReflectGet),
    ("has", Native::ReflectHas),
    ("set", Native::ReflectSet),
    ("deleteProperty", Native::ReflectDelete),
    ("ownKeys", Native::ObjectKeys),
];

const JSON: Natives = &[("stringify", Native::JsonStringify), ("parse", Native::JsonParse)];

const NUMBER: Natives = &[
    ("isInteger", Native::NumberIs(math::is_integer)),
    ("isFinite", Native::NumberIs(f64::is_finite)),
    ("isNaN", Native::NumberIs(f64::is_nan)),
    ("isSafeInteger", Native::NumberIs(math::is_safe_integer)),
    ("parseInt", Native::ParseInt),
    ("parseFloat", Native::ParseFloat),
];

const NUMBER_NUMBERS: Numbers = &[
    ("MAX_SAFE_INTEGER", 9_007_199_254_740_991.0),
    ("MIN_SAFE_INTEGER", -9_007_199_254_740_991.0),
    ("POSITIVE_INFINITY", f64::INFINITY),
    ("NEGATIVE_INFINITY", f64::NEG_INFINITY),
    ("MAX_VALUE", f64::MAX),
    ("MIN_VALUE", 5e-324),
    ("EPSILON", f64::EPSILON),
    ("NaN", f64::NAN),
];

const PROMISE: Natives = &[
    ("resolve", Native::PromiseResolved),
    ("reject", Native::PromiseRejected),
    ("all", Native::PromiseAll),
    ("any", Native::PromiseAny),
    ("race", Native::PromiseRace),
    ("allSettled", Native::PromiseAllSettled),
];

const CLASSES: &[(&str, Native, Natives, Numbers)] = &[
    ("Map", Native::Map, &[], &[]),
    ("Set", Native::Set, &[], &[]),
    ("WeakMap", Native::Map, &[], &[]),
    ("WeakSet", Native::Set, &[], &[]),
    ("RegExp", Native::Regex, &[], &[]),
    ("Proxy", Native::Proxy, &[], &[]),
    ("ArrayBuffer", Native::ArrayBuffer, &[], &[]),
    ("Uint8Array", Native::Bytes, &[], &[]),
    ("TextEncoder", Native::TextEncoder, &[], &[]),
    ("TextDecoder", Native::TextDecoder, &[], &[]),
    ("EventSource", Native::EventSource, &[], &[]),
    ("WebSocket", Native::WebSocket, &[], &[]),
    ("Boolean", Native::Boolean, &[], &[]),
    ("Number", Native::Number, NUMBER, NUMBER_NUMBERS),
    ("String", Native::String, &[("fromCharCode", Native::FromCharCode), ("fromCodePoint", Native::FromCharCode)], &[]),
    ("Date", Native::Date, &[("now", Native::DateNow), ("parse", Native::DateParse)], &[]),
];

impl<H: Host> Machine<H> {
    fn define(&mut self, scope: ScopeId, name: &str, value: Value) -> Result<(), Stop> {
        let name = self.heap.string(name.as_bytes())?;
        self.heap.define(scope, name, value)
    }

    fn object_of(&mut self, natives: Natives, numbers: Numbers) -> Result<ObjectId, Stop> {
        let object = self.heap.new_object(Kind::Plain)?;
        for &(name, native) in natives {
            let name = self.heap.string(name.as_bytes())?;
            let native = self.new_native(native)?;
            self.heap.set(object, name, native)?;
        }
        for &(name, number) in numbers {
            let name = self.heap.string(name.as_bytes())?;
            self.heap.set(object, name, number.into())?;
        }
        Ok(object)
    }

    fn define_class(
        &mut self,
        scope: ScopeId,
        name: &str,
        native: Native,
        natives: Natives,
        numbers: Numbers,
    ) -> Result<Option<ObjectId>, Stop> {
        let class = self.new_native(native)?;
        let statics = self.object_of(natives, numbers)?;
        if let Some(id) = class.object() {
            self.heap.callable_mut(id).statics = Some(statics);
        }
        self.define(scope, name, class)?;
        Ok(class.object())
    }

    pub fn install_globals(&mut self, scope: ScopeId) -> Result<(), Stop> {
        for &(name, native) in FUNCTIONS {
            let function = self.new_native(native)?;
            self.define(scope, name, function)?;
        }
        for (name, natives, numbers) in [
            ("console", CONSOLE, &[][..]),
            ("localStorage", STORAGE, &[]),
            ("Math", MATH, MATH_NUMBERS),
            ("Reflect", REFLECT, &[]),
            ("JSON", JSON, &[]),
        ] {
            let object = self.object_of(natives, numbers)?;
            self.define(scope, name, Value::Object(object))?;
        }
        let document = self.object_of(DOCUMENT, &[])?;
        self.define(scope, "document", Value::Object(document))?;
        self.document = Some(document);
        let location = Value::Object(self.new_location()?);
        self.define(scope, "location", location)?;
        let window = self.heap.new_object(Kind::Plain)?;
        self.heap.set(window, names::LOCATION, location)?;
        self.define(scope, "window", Value::Object(window))?;
        for &(name, native, natives, numbers) in CLASSES {
            self.define_class(scope, name, native, natives, numbers)?;
        }
        self.object_class = self.define_class(scope, "Object", Native::Object, OBJECT, &[])?;
        self.promise_class = self.define_class(scope, "Promise", Native::Promise, PROMISE, &[])?;
        const ARRAY: Natives = &[("isArray", Native::IsArray), ("from", Native::ArrayFrom), ("of", Native::ArrayOf)];
        self.array_class = self.define_class(scope, "Array", Native::Array, ARRAY, &[])?;
        if let Some(symbol) = self.define_class(scope, "Symbol", Native::Symbol, &[], &[])? {
            let statics = self.statics(symbol)?;
            self.heap.set(statics, names::ITERATOR, Value::Symbol(1, names::SYMBOL_ITERATOR))?;
        }
        let error = self.define_class(scope, "Error", Native::Error(names::ERROR), &[], &[])?;
        for (name, text) in
            [(names::TYPE_ERROR, "TypeError"), (names::RANGE_ERROR, "RangeError"), (names::SYNTAX_ERROR, "SyntaxError")]
        {
            if let Some(class) = self.define_class(scope, text, Native::Error(name), &[], &[])? {
                self.heap.callable_mut(class).parent = error;
            }
        }
        self.define(scope, "Infinity", f64::INFINITY.into())?;
        self.define(scope, "NaN", f64::NAN.into())?;
        let everything = self.heap.new_object(Kind::Plain)?;
        for name in ["globalThis", "self"] {
            self.define(scope, name, Value::Object(everything))?;
        }
        for at in 0..self.heap.scope(scope).names.len() {
            let known = self.heap.scope(scope);
            self.heap.set(everything, known.names[at], known.values[at])?;
        }
        Ok(())
    }
}
