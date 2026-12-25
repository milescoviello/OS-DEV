use crate::heap::{Kind, Str};
use crate::library::nth;
use crate::machine::Machine;
use crate::value::Value;
use crate::{Eval, Host, Stop};

macro_rules! natives {
    ($($name:ident => $method:ident,)*) => {
        #[derive(Clone, Copy, Debug)]
        pub enum Native {
            Math(fn(f64) -> f64),
            MathOfTwo(fn(f64, f64) -> f64),
            Is(fn(f64) -> bool),
            NumberIs(fn(f64) -> bool),
            Error(Str),
            $($name,)*
        }

        impl<H: Host> Machine<H> {
            pub fn call_native(&mut self, native: Native, arguments: &[Value]) -> Eval {
                let first = nth(arguments, 0);
                match native {
                    Native::Math(function) => self.as_number(first).map(|x| function(x).into()),
                    Native::MathOfTwo(function) => {
                        Ok(function(self.as_number(first)?, self.as_number(nth(arguments, 1))?).into())
                    }
                    Native::Is(test) => self.as_number(first).map(|x| test(x).into()),
                    Native::NumberIs(test) => Ok(first.as_number().is_some_and(test).into()),
                    Native::Error(name) => self.make_error(name, arguments),
                    $(Native::$name => self.$method(arguments),)*
                }
            }
        }
    };
}

natives! {
    Print => print,
    DocumentWrite => document_write,
    SetTimer => set_timer,
    ClearTimer => clear_timer,
    String => make_string,
    Number => make_number,
    Boolean => make_boolean,
    Symbol => make_symbol,
    FromCharCode => string_from_codes,
    ParseInt => parse_int,
    ParseFloat => parse_float,
    Max => largest,
    Min => smallest,
    Hypotenuse => hypotenuse,
    Random => random,
    Object => make_object,
    ObjectKeys => object_keys,
    ObjectValues => object_values,
    ObjectEntries => object_entries,
    ObjectAssign => object_assign,
    ObjectFromEntries => object_from_entries,
    ObjectFreeze => object_freeze,
    ObjectIsFrozen => object_is_frozen,
    ObjectIs => object_is,
    ObjectHasOwn => object_has_own,
    DefineProperty => object_define_property,
    DefineProperties => object_define_properties,
    Descriptor => object_descriptor,
    Descriptors => object_descriptors,
    ObjectCreate => object_create,
    Prototype => object_prototype,
    SetPrototype => object_set_prototype,
    ReflectGet => reflect_get,
    ReflectHas => reflect_has,
    ReflectSet => reflect_set,
    ReflectDelete => reflect_delete,
    Array => make_array,
    IsArray => is_array,
    ArrayFrom => array_from,
    ArrayOf => array_of,
    JsonStringify => json_stringify,
    JsonParse => json_parse,
    Map => make_map,
    Set => make_set,
    Proxy => make_proxy,
    Regex => make_regex,
    ArrayBuffer => make_array_buffer,
    Bytes => make_bytes,
    TextEncoder => make_text_encoder,
    TextDecoder => make_text_decoder,
    EncodeText => encode_text,
    DecodeText => decode_text,
    EncodeUri => encode_uri,
    EncodeUriComponent => encode_uri_component,
    DecodeUri => decode_uri,
    StructuredClone => structured_clone,
    Date => make_date,
    DateNow => date_now,
    DateParse => date_parse,
    Promise => make_promise,
    Resolve => resolve,
    Reject => reject,
    PromiseResolved => promise_resolved,
    PromiseRejected => promise_rejected,
    PromiseAll => promise_all,
    PromiseAny => promise_any,
    PromiseRace => promise_race,
    PromiseAllSettled => promise_all_settled,
    Fetch => fetch,
    ReplyText => reply_text,
    ReplyJson => reply_json,
    ReplyArrayBuffer => reply_array_buffer,
    ReplyBytes => reply_bytes,
    EventSource => make_event_source,
    CloseEventSource => close_event_source,
    RunEventSource => run_event_source,
    WebSocket => make_web_socket,
    SendMessage => send_message,
    CloseWebSocket => close_web_socket,
    RunWebSocket => run_web_socket,
    StoredItem => stored_item,
    StoreItem => store_item,
    RemoveItem => remove_item,
    ClearItems => clear_items,
    ElementById => element_by_id,
    CreateElement => create_element,
    QuerySelector => query_selector,
    QuerySelectorAll => query_selector_all,
    ElementsByClass => elements_by_class,
}

impl<H: Host> Machine<H> {
    pub fn new_native(&mut self, native: Native) -> Eval {
        let id = self.heap.new_object(Kind::Function)?;
        self.heap.callable_mut(id).native = Some(native);
        Ok(Value::Native(id))
    }

    fn largest(&mut self, arguments: &[Value]) -> Eval {
        self.best(arguments, f64::NEG_INFINITY, f64::gt)
    }

    fn smallest(&mut self, arguments: &[Value]) -> Eval {
        self.best(arguments, f64::INFINITY, f64::lt)
    }

    fn make_string(&mut self, arguments: &[Value]) -> Eval {
        arguments.first().map_or(Ok(Str::EMPTY), |&value| self.as_text(value)).map(Value::String)
    }

    fn make_number(&mut self, arguments: &[Value]) -> Eval {
        arguments.first().map_or(Ok(0.0), |&value| self.as_number(value)).map(Value::Number)
    }

    fn make_boolean(&mut self, arguments: &[Value]) -> Eval {
        Ok(nth(arguments, 0).is_truthy().into())
    }

    fn make_symbol(&mut self, arguments: &[Value]) -> Eval {
        let description = match nth(arguments, 0) {
            Value::Undefined => Str::EMPTY,
            description => self.as_text(description)?,
        };
        self.last_symbol = self.last_symbol.checked_add(1).ok_or(Stop::OutOfMemory)?;
        Ok(Value::Symbol(self.last_symbol, description))
    }
}
