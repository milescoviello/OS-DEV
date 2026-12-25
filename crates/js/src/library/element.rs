use alloc::vec::Vec;

use crate::heap::{Heap, Kind, ObjectId, Str};
use crate::host::{Content, Drawing, Element, Shape};
use crate::library::{first_two, nth};
use crate::machine::Machine;
use crate::value::Value;
use crate::{Eval, Host, Stop, names, number};

const MAX_FOUND: usize = 256;

fn element_at(heap: &Heap, id: ObjectId) -> Element<'_> {
    let (name, place) = first_two(heap.values(id));
    match place {
        Value::Number(at) => Element::At(at as i32),
        _ => Element::Named(name.as_string().map_or(&[], |name| heap.text(name))),
    }
}

fn attribute_of(property: &[u8]) -> Option<&[u8]> {
    match property {
        b"className" => Some(b"class"),
        b"href" | b"src" | b"name" | b"title" | b"alt" | b"placeholder" | b"type" => Some(property),
        _ => None,
    }
}

fn content_of(property: &[u8]) -> Option<Content> {
    match property {
        b"value" => Some(Content::Value),
        b"checked" => Some(Content::Checked),
        b"innerHTML" => Some(Content::Html),
        b"textContent" | b"innerText" => Some(Content::Text),
        _ => None,
    }
}

fn words(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    text.split(|byte| matches!(byte, b' ' | b'\t')).filter(|word| !word.is_empty())
}

impl<H: Host> Machine<H> {
    pub fn named_element(&mut self, name: Str) -> Eval {
        let element = self.heap.new_object(Kind::Element)?;
        self.heap.push_value(element, name.into())?;
        Ok(Value::Object(element))
    }

    fn placed_element(&mut self, at: i32) -> Eval {
        let element = self.heap.new_object(Kind::Element)?;
        self.heap.extend(element, &[Str::EMPTY.into(), at.into()])?;
        Ok(Value::Object(element))
    }

    fn maybe_element(&mut self, at: Option<i32>) -> Eval {
        at.map_or(Ok(Value::Null), |at| self.placed_element(at))
    }

    fn elements(&mut self, places: &[i32]) -> Eval {
        let made = self.heap.new_array(&[])?;
        for &at in places.iter().take(MAX_FOUND) {
            let element = self.placed_element(at)?;
            self.push_onto(made, element)?;
        }
        Ok(made)
    }

    fn text_argument(&mut self, value: Value) -> Result<Str, Stop> {
        if matches!(value, Value::Undefined) { Ok(Str::EMPTY) } else { self.as_text(value) }
    }

    pub fn element_by_id(&mut self, arguments: &[Value]) -> Eval {
        let name = self.text_argument(nth(arguments, 0))?;
        self.named_element(name)
    }

    pub fn create_element(&mut self, arguments: &[Value]) -> Eval {
        let element = self.heap.new_object(Kind::Plain)?;
        let tag = if arguments.is_empty() { names::DIV } else { self.as_text(arguments[0])? };
        self.heap.set(element, names::TAG_NAME, tag.into())?;
        Ok(Value::Object(element))
    }

    pub fn query_selector(&mut self, arguments: &[Value]) -> Eval {
        let selector = self.text_argument(nth(arguments, 0))?;
        let text = self.heap.text(selector);
        if let [b'#', name @ ..] = text
            && !name.is_empty()
            && !name.iter().any(|byte| b".#[ ".contains(byte))
        {
            return self.named_element(selector.slice(1, selector.len()));
        }
        let found = self.host.query(text, 1).first().copied();
        self.maybe_element(found)
    }

    pub fn query_selector_all(&mut self, arguments: &[Value]) -> Eval {
        let selector = self.text_argument(nth(arguments, 0))?;
        let found = self.host.query(self.heap.text(selector), MAX_FOUND);
        self.elements(&found)
    }

    pub fn elements_by_class(&mut self, arguments: &[Value]) -> Eval {
        let class = self.text_argument(nth(arguments, 0))?;
        let selector = [b".", self.heap.text(class)].concat();
        let found = self.host.query(&selector, MAX_FOUND);
        self.elements(&found)
    }

    pub fn element_member(&mut self, id: ObjectId, name: &[u8]) -> Eval {
        let element = element_at(&self.heap, id);
        let text = match name {
            b"classList" => {
                let list = self.heap.new_object(Kind::ClassList)?;
                let parts = crate::heap::copy(self.heap.values(id))?;
                self.heap.extend(list, &parts)?;
                return Ok(Value::Object(list));
            }
            b"children" => {
                let children = self.host.children(element);
                return self.elements(&children);
            }
            b"parentElement" | b"parentNode" => {
                let parent = self.host.parent(element);
                return self.maybe_element(parent);
            }
            b"nextElementSibling" | b"previousElementSibling" => {
                let sibling = self.host.sibling(element, name == b"nextElementSibling");
                return self.maybe_element(sibling);
            }
            b"checked" => return Ok((self.host.content(element, Content::Checked) == b"1").into()),
            b"id" => match element {
                Element::Named(name) => name.to_vec(),
                Element::At(_) => self.host.attribute(element, name).unwrap_or_default(),
            },
            b"tagName" | b"nodeName" => self.host.tag(element),
            _ => match (attribute_of(name), content_of(name)) {
                (Some(attribute), _) => self.host.attribute(element, attribute).unwrap_or_default(),
                (_, Some(kind)) => self.host.content(element, kind),
                _ => return Ok(Value::Undefined),
            },
        };
        self.heap.string(&text).map(Value::String)
    }

    pub fn set_element_member(&mut self, id: ObjectId, name: Str, value: Value) -> Result<(), Stop> {
        let property = self.name(name);
        if property.starts_with(b"on") && (value.is_nullish() || self.heap.is_callable(value)) {
            return self.listen(id, name.slice(2, name.len()), value);
        }
        let text = self.as_text(value)?;
        let (element, text) = (element_at(&self.heap, id), self.heap.text(text));
        if let Some(attribute) = attribute_of(&property) {
            self.host.set_attribute(element, attribute, text);
        } else if let Some(kind) = content_of(&property) {
            self.host.set_content(element, kind, text);
        }
        Ok(())
    }

    fn listen(&mut self, id: ObjectId, event: Str, callback: Value) -> Result<(), Stop> {
        let name = nth(self.heap.values(id), 0).as_string().unwrap_or(Str::EMPTY);
        let Some(handlers) = self.handlers.filter(|_| !name.is_empty() && !event.is_empty()) else { return Ok(()) };
        let key = self.heap.join(&[event, names::SPACE, name])?;
        if !self.heap.is_callable(callback) {
            self.heap.delete(handlers, key);
            return Ok(());
        }
        self.heap.set(handlers, key, callback)?;
        if self.heap.text(event) == b"click" {
            self.host.set_attribute(element_at(&self.heap, id), b"data-jsh", b"1");
        }
        Ok(())
    }

    pub fn element_method(&mut self, id: ObjectId, name: &[u8], arguments: &[Value]) -> Eval {
        let (first, second) = first_two(arguments);
        if name == b"appendChild" {
            return self.append_child(id, first);
        }
        if name == b"getContext" {
            return self.canvas(id);
        }
        let text = self.text_argument(first)?;
        let element = element_at(&self.heap, id);
        let argument = self.heap.text(text);
        match name {
            b"remove" => self.host.set_content(element, Content::Removed, b""),
            b"hasAttribute" => return Ok(self.host.attribute(element, argument).is_some().into()),
            b"getAttribute" => {
                return match self.host.attribute(element, argument) {
                    Some(value) => self.heap.string(&value).map(Value::String),
                    None => Ok(Value::Null),
                };
            }
            b"setAttribute" => {
                let value = self.text_argument(second)?;
                let value = self.heap.text(value);
                self.host.set_attribute(element_at(&self.heap, id), self.heap.text(text), value);
            }
            b"removeAttribute" => self.host.remove_attribute(element, argument),
            b"addEventListener" if self.heap.is_callable(second) => self.listen(id, text, second)?,
            b"addEventListener" => {}
            b"removeEventListener" => self.listen(id, text, Value::Null)?,
            b"matches" => return Ok(self.host.matches(element, argument).into()),
            b"closest" => {
                let closest = self.host.closest(element, argument);
                return self.maybe_element(closest);
            }
            _ => return Err(Stop::Failed("no such element method")),
        }
        Ok(Value::Undefined)
    }

    fn child_html(&self, child: ObjectId) -> Vec<u8> {
        let own = |name| self.heap.get(child, name).and_then(Value::as_string).map(|text| self.heap.text(text));
        let tag = own(names::TAG_NAME).filter(|tag| !tag.is_empty()).unwrap_or(b"div");
        let mut html = [b"<", tag].concat();
        for (attribute, name) in [(&b" id=\""[..], names::ID), (b" class=\"", names::CLASS_NAME)] {
            if let Some(value) = own(name).filter(|value| !value.is_empty()) {
                html.extend_from_slice(attribute);
                html.extend(value.iter().filter(|byte| !matches!(byte, b'"' | b'<' | b'>')));
                html.push(b'"');
            }
        }
        html.push(b'>');
        if let Some(inner) = own(names::INNER_HTML).filter(|inner| !inner.is_empty()) {
            html.extend_from_slice(inner);
        } else {
            for byte in own(names::TEXT_CONTENT).unwrap_or(b"") {
                match byte {
                    b'<' => html.extend_from_slice(b"&lt;"),
                    b'>' => html.extend_from_slice(b"&gt;"),
                    b'&' => html.extend_from_slice(b"&amp;"),
                    _ => html.push(*byte),
                }
            }
        }
        html.extend([b"</", tag, b">"].concat());
        html
    }

    fn append_child(&mut self, id: ObjectId, child: Value) -> Eval {
        let Value::Object(added) = child else { return Ok(Value::Undefined) };
        let html = self.child_html(added);
        let element = element_at(&self.heap, id);
        let mut inner = self.host.content(element, Content::Html);
        inner.extend(html);
        self.host.set_content(element, Content::Html, &inner);
        Ok(child)
    }

    pub fn class_list_method(&mut self, id: ObjectId, name: &[u8], arguments: &[Value]) -> Eval {
        let class = self.text_argument(nth(arguments, 0))?;
        let (element, class) = (element_at(&self.heap, id), self.heap.text(class));
        let known = self.host.attribute(element, b"class").unwrap_or_default();
        let is_there = words(&known).any(|word| word == class);
        let is_wanted = match name {
            b"contains" => return Ok(is_there.into()),
            b"add" => true,
            b"remove" => false,
            b"toggle" => arguments.get(1).map_or(!is_there, |wanted| wanted.is_truthy()),
            _ => return Err(Stop::Failed("no such classList method")),
        };
        if is_wanted != is_there && !class.is_empty() {
            let kept: Vec<&[u8]> =
                words(&known).filter(|&word| word != class).chain(is_wanted.then_some(class)).collect();
            self.host.set_attribute(element, b"class", &kept.join(&b' '));
        }
        Ok(if name == b"toggle" { is_wanted.into() } else { Value::Undefined })
    }

    fn canvas(&mut self, id: ObjectId) -> Eval {
        let canvas = self.heap.new_object(Kind::Canvas)?;
        self.heap.set(canvas, names::CANVAS_ID, nth(self.heap.values(id), 0))?;
        self.heap.set(canvas, names::FILL_STYLE, names::BLACK.into())?;
        self.heap.set(canvas, names::STROKE_STYLE, names::BLACK.into())?;
        self.heap.set(canvas, names::LINE_WIDTH, 1.into())?;
        Ok(Value::Object(canvas))
    }

    pub fn canvas_method(&mut self, id: ObjectId, name: &[u8], arguments: &[Value]) -> Eval {
        let (shape, given) = match name {
            b"moveTo" | b"lineTo" => (Shape::Line, arguments),
            b"fillText" => (Shape::Text, arguments.get(1..).unwrap_or(&[])),
            b"fillRect" => (Shape::FilledRectangle, arguments),
            b"strokeRect" => (Shape::Rectangle, arguments),
            b"clearRect" => (Shape::ClearedRectangle, arguments),
            b"arc" => (Shape::Circle, arguments.get(..3).unwrap_or(arguments)),
            _ => return Ok(Value::Undefined),
        };
        let mut numbers = [0; 4];
        for (number, &argument) in numbers.iter_mut().zip(given) {
            *number = self.as_int(argument)?;
        }
        let text = if shape == Shape::Text { Some(self.text_argument(nth(arguments, 0))?) } else { None };
        let own = |name| self.heap.get(id, name).unwrap_or(Value::Undefined);
        let own_text = |name| own(name).as_string();
        if shape == Shape::Line {
            let to = [numbers[0], numbers[1]];
            let from = [names::CANVAS_X, names::CANVAS_Y].map(|name| own(name).as_number().map_or(0, number::to_int));
            numbers = [from[0], from[1], to[0], to[1]];
        }
        let is_filled = matches!(shape, Shape::Text | Shape::FilledRectangle);
        let color = match shape {
            Shape::ClearedRectangle => Str::EMPTY,
            _ => own_text(if is_filled { names::FILL_STYLE } else { names::STROKE_STYLE }).unwrap_or(names::BLACK),
        };
        let is_drawn_with_lines = !is_filled && shape != Shape::ClearedRectangle;
        let line_width = own(names::LINE_WIDTH).as_number().filter(|&width| is_drawn_with_lines && width >= 1.0);
        let canvas = own_text(names::CANVAS_ID).unwrap_or(Str::EMPTY);
        if name != b"moveTo" {
            let drawing = Drawing {
                shape,
                numbers,
                color: self.heap.text(color),
                text: text.map(|text| self.heap.text(text)),
                line_width: line_width.map_or(1, number::to_int),
            };
            self.host.draw(self.heap.text(canvas), &drawing);
        }
        if shape == Shape::Line {
            self.heap.set(id, names::CANVAS_X, numbers[2].into())?;
            self.heap.set(id, names::CANVAS_Y, numbers[3].into())?;
        }
        Ok(Value::Undefined)
    }
}
