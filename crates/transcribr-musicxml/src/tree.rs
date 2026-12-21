//! A MusicXML document as a tree of elements, for changing documents
//! from other programs without losing what our own score model has no
//! place for (lyrics, articulations, fingerings, ...). Comments and
//! processing instructions are dropped; text is kept.

use std::io::Cursor;

use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};
use quick_xml::{Reader, Writer};

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Element {
    pub name: String,
    pub attributes: Vec<(String, String)>,
    pub children: Vec<Element>,
    /// The text directly in it. MusicXML has no mixed content, so an
    /// element has text or children, not both.
    pub text: String,
}

impl Element {
    pub fn new(name: &str) -> Element {
        Element {
            name: name.to_string(),
            ..Element::default()
        }
    }

    pub fn with_text(name: &str, text: impl Into<String>) -> Element {
        Element {
            text: text.into(),
            ..Element::new(name)
        }
    }

    pub fn attribute(mut self, name: &str, value: &str) -> Element {
        self.set(name, value);
        self
    }

    pub fn child(mut self, child: Element) -> Element {
        self.children.push(child);
        self
    }

    pub fn is(&self, name: &str) -> bool {
        self.name == name
    }

    pub fn get(&self, attribute: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(n, _)| n == attribute)
            .map(|(_, v)| v.as_str())
    }

    pub fn set(&mut self, attribute: &str, value: &str) {
        match self.attributes.iter_mut().find(|(n, _)| n == attribute) {
            Some((_, v)) => *v = value.to_string(),
            None => self
                .attributes
                .push((attribute.to_string(), value.to_string())),
        }
    }

    /// The first child with this name.
    pub fn find(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.is(name))
    }

    pub fn find_mut(&mut self, name: &str) -> Option<&mut Element> {
        self.children.iter_mut().find(|c| c.is(name))
    }

    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> {
        self.children.iter().filter(move |c| c.is(name))
    }

    /// The first child's text, trimmed.
    pub fn text_of(&self, name: &str) -> Option<&str> {
        self.find(name).map(|c| c.text.trim())
    }

    /// The first child's text as a whole number.
    pub fn number_of(&self, name: &str) -> Option<i64> {
        self.text_of(name)?.parse().ok()
    }

    /// Calls `f` on this element and everything in it.
    pub fn visit_mut(&mut self, f: &mut impl FnMut(&mut Element)) {
        f(self);
        for child in &mut self.children {
            child.visit_mut(f);
        }
    }

    /// Whether this element or anything in it satisfies `f`.
    pub fn any(&self, f: &impl Fn(&Element) -> bool) -> bool {
        f(self) || self.children.iter().any(|c| c.any(f))
    }

    pub fn parse(xml: &str) -> Result<Element, String> {
        let mut reader = Reader::from_str(xml);
        // A holder for the root element; the last is the innermost open.
        let mut open = vec![Element::default()];
        loop {
            match reader.read_event().map_err(|e| e.to_string())? {
                Event::Start(e) => open.push(start(&e)?),
                Event::Empty(e) => {
                    let element = start(&e)?;
                    open.last_mut().expect("the holder").children.push(element);
                }
                Event::End(_) => {
                    let mut element = open.pop().expect("the reader checks end tags");
                    if !element.children.is_empty() {
                        // Only the document's own indentation.
                        element.text.clear();
                    }
                    open.last_mut()
                        .ok_or("an end tag without its start")?
                        .children
                        .push(element);
                }
                Event::Text(t) => {
                    let text = t.unescape().map_err(|e| e.to_string())?;
                    open.last_mut().expect("the holder").text.push_str(&text);
                }
                Event::CData(t) => {
                    let text = String::from_utf8_lossy(&t).into_owned();
                    open.last_mut().expect("the holder").text.push_str(&text);
                }
                Event::Eof => break,
                _ => {}
            }
        }
        if open.len() != 1 {
            return Err("the file ends in the middle of the score".to_string());
        }
        let mut roots = open.remove(0).children;
        match roots.len() {
            1 => Ok(roots.remove(0)),
            _ => Err("not an XML document".to_string()),
        }
    }

    pub fn write(&self) -> String {
        let mut writer = Writer::new_with_indent(Cursor::new(Vec::new()), b' ', 2);
        let result = writer
            .write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))
            .map_err(|e| e.to_string())
            .and_then(|()| self.write_to(&mut writer));
        result.expect("writing to memory can't fail");
        String::from_utf8(writer.into_inner().into_inner()).expect("only UTF-8 was written")
    }

    fn write_to(&self, writer: &mut Writer<Cursor<Vec<u8>>>) -> Result<(), String> {
        let mut start = BytesStart::new(self.name.as_str());
        for (name, value) in &self.attributes {
            start.push_attribute((name.as_str(), value.as_str()));
        }
        let mut write = |event| writer.write_event(event).map_err(|e| e.to_string());
        if self.children.is_empty() && self.text.is_empty() {
            return write(Event::Empty(start));
        }
        write(Event::Start(start))?;
        if self.children.is_empty() {
            write(Event::Text(BytesText::new(&self.text)))?;
        }
        for child in &self.children {
            child.write_to(writer)?;
        }
        writer
            .write_event(Event::End(BytesEnd::new(self.name.as_str())))
            .map_err(|e| e.to_string())
    }
}

fn start(e: &BytesStart) -> Result<Element, String> {
    let mut element = Element::new(&String::from_utf8_lossy(e.name().as_ref()));
    for attribute in e.attributes() {
        let attribute = attribute.map_err(|e| e.to_string())?;
        element.attributes.push((
            String::from_utf8_lossy(attribute.key.as_ref()).into_owned(),
            attribute
                .unescape_value()
                .map_err(|e| e.to_string())?
                .into_owned(),
        ));
    }
    Ok(element)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_reads_back_as_written() {
        let xml = "<?xml version=\"1.0\"?><!DOCTYPE a><a b=\"&lt;&quot;1\">\n  \
                   <c>x &amp; y</c><!-- note --><d/>\n  <e> </e></a>";
        let tree = Element::parse(xml).unwrap();
        assert_eq!(tree.get("b"), Some("<\"1"));
        assert_eq!(tree.find("c").unwrap().text, "x & y");
        assert_eq!(tree.find("e").unwrap().text, " ");
        assert_eq!(tree.children.len(), 3);
        assert_eq!(Element::parse(&tree.write()).unwrap(), tree);
    }

    #[test]
    fn broken_documents_are_errors() {
        for xml in ["", "hello", "<a><b></a>", "<a><b>", "<a/><b/>"] {
            assert!(Element::parse(xml).is_err(), "{xml:?}");
        }
    }
}
