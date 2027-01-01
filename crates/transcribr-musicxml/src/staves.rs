//! Making one part of several staves, as a piano's, from parts of one each.

use std::collections::BTreeMap;

use crate::check_musicxml;
use crate::merge::{mark, side, words, Cursor, Side};
use crate::tree::Element;

/// How many voices a staff has, as score editors number them.
const VOICES: i64 = 4;

/// Makes each part that `joined` says so, in the order of the part list, a
/// further staff of the part before it. The parts have to be ours, of one
/// score: with the same bars, and time counted alike. The score comes back
/// as it was if that can't be done.
pub fn join_staves(musicxml: &str, joined: &[bool]) -> String {
    if !joined.iter().skip(1).any(|&j| j) {
        return musicxml.to_string();
    }
    Element::parse(musicxml)
        .ok()
        .and_then(|root| join(root, joined))
        .map(|root| root.write())
        .filter(|xml| check_musicxml(xml).is_ok())
        .unwrap_or_else(|| musicxml.to_string())
}

fn join(mut root: Element, joined: &[bool]) -> Option<Element> {
    let mut staves: Vec<Vec<Element>> = Vec::new();
    for (index, part) in root.all("part").enumerate() {
        match staves.last_mut() {
            Some(last) if joined.get(index) == Some(&true) => last.push(part.clone()),
            _ => staves.push(vec![part.clone()]),
        }
    }
    let kept: Vec<String> = staves
        .iter()
        .filter_map(|s| s[0].get("id").map(str::to_string))
        .collect();
    let list = root.find_mut("part-list")?;
    list.children.retain(|e| {
        !e.is("score-part") || e.get("id").is_some_and(|id| kept.iter().any(|k| k == id))
    });
    root.children.retain(|c| !c.is("part"));
    for staves in staves {
        root.children.push(one_part(staves)?);
    }
    Some(root)
}

fn one_part(staves: Vec<Element>) -> Option<Element> {
    if staves.len() == 1 {
        return staves.into_iter().next();
    }
    let bars = staves[0].children.len();
    if staves.iter().any(|s| s.children.len() != bars) {
        return None;
    }
    let mut part = staves[0].clone();
    let mut whole = 4;
    for bar in 0..bars {
        let measures: Vec<&Element> = staves.iter().map(|s| &s.children[bar]).collect();
        let opening: Vec<Option<&Element>> =
            measures.iter().map(|m| m.find("attributes")).collect();
        let attributes = attributes(&opening, bar == 0);
        whole = attributes
            .number_of("divisions")
            .map_or(whole, |d| d.max(1) * 4);
        let on_top: Vec<String> = measures[0]
            .children
            .iter()
            .filter(|c| mark(c).is_some())
            .map(words)
            .collect();
        let mut children = Vec::new();
        children.extend(measures[0].all("print").cloned());
        if !attributes.children.is_empty() {
            children.push(attributes);
        }
        let barline = |s: Side| {
            let of_side = move |b: &&Element| side(b) == Some(s);
            measures[0].all("barline").filter(of_side).cloned()
        };
        children.extend(barline(Side::Left));
        for (k, measure) in measures.iter().enumerate() {
            let mut cursor = Cursor::new(whole);
            let music = measure.children.iter().filter(|c| {
                !matches!(c.name.as_str(), "print" | "attributes" | "barline")
                    // The whole score's, said over the top staff.
                    && (k == 0 || mark(c).is_none() || !on_top.contains(&words(c)))
            });
            for child in music {
                cursor.pass(child);
                children.push(on_staff(child.clone(), k as i64));
            }
            if k + 1 < measures.len() && cursor.at.is_positive() {
                let back = cursor.at.num() * whole / cursor.at.den();
                let duration = Element::with_text("duration", back.to_string());
                children.push(Element::new("backup").child(duration));
            }
        }
        children.extend(barline(Side::Right));
        part.children[bar].children = children;
    }
    number_lines(&mut part);
    Some(part)
}

/// What a bar's staves start with, as one.
fn attributes(of: &[Option<&Element>], first: bool) -> Element {
    let all = |name: &'static str| of.iter().map(move |a| a.and_then(|a| a.find(name)));
    let top = |name: &'static str| all(name).next().flatten().cloned();
    let numbered = |name: &'static str| {
        all(name).enumerate().filter_map(|(k, e)| {
            let number = (k + 1).to_string();
            e.map(|e| e.clone().attribute("number", &number))
        })
    };
    let mut out = Element::new("attributes");
    out.children.extend(top("divisions"));
    if all("key").all(|k| k == all("key").next().flatten()) {
        out.children.extend(top("key"));
    } else {
        out.children.extend(numbered("key"));
    }
    out.children.extend(all("time").flatten().next().cloned());
    if first {
        let count = of.len().to_string();
        out.children.push(Element::with_text("staves", count));
    }
    out.children.extend(numbered("clef"));
    out.children.extend(top("transpose"));
    // Bars of rest are printed as one only if all staves rest.
    if all("measure-style").all(|s| s == all("measure-style").next().flatten()) {
        out.children.extend(top("measure-style"));
    }
    out
}

/// A note, mark or chord symbol, on staff `k` (counting from 0).
fn on_staff(mut e: Element, k: i64) -> Element {
    let before: &[&str] = match e.name.as_str() {
        "note" => &[
            "grace",
            "cue",
            "chord",
            "pitch",
            "unpitched",
            "rest",
            "duration",
            "tie",
            "instrument",
            "footnote",
            "level",
            "voice",
            "type",
            "dot",
            "accidental",
            "time-modification",
            "stem",
            "notehead",
            "notehead-text",
        ],
        "direction" => &["direction-type", "offset", "footnote", "level", "voice"],
        "harmony" => &[
            "root",
            "numeral",
            "function",
            "kind",
            "inversion",
            "bass",
            "degree",
            "frame",
            "offset",
            "footnote",
            "level",
        ],
        _ => return e,
    };
    if let Some(voice) = e.find_mut("voice") {
        let number: i64 = voice.text.trim().parse().unwrap_or(1);
        voice.text = (number + VOICES * k).to_string();
    }
    let at = e
        .children
        .iter()
        .rposition(|c| before.contains(&c.name.as_str()))
        .map_or(0, |i| i + 1);
    let staff = Element::with_text("staff", (k + 1).to_string());
    e.children.insert(at, staff);
    e
}

/// Gives lines that are there at the same time numbers of their own.
fn number_lines(part: &mut Element) {
    // By kind, staff and number there: the number here.
    let mut open: BTreeMap<(String, i64, String), usize> = BTreeMap::new();
    for e in part.children.iter_mut().flat_map(|m| &mut m.children) {
        let staff = e.number_of("staff").unwrap_or(1);
        for holder in &mut e.children {
            if holder.is("direction-type") {
                for wedge in holder.children.iter_mut().filter(|w| w.is("wedge")) {
                    wedge.set("number", &staff.to_string());
                }
            }
            if !holder.is("notations") {
                continue;
            }
            let mut closed = Vec::new();
            for line in &mut holder.children {
                if !["slur", "glissando", "slide"].contains(&line.name.as_str()) {
                    continue;
                }
                let own = line.get("number").unwrap_or("1").to_string();
                let key = (line.name.clone(), staff, own);
                let number = if line.get("type") == Some("start") {
                    let taken = |n: &usize| {
                        let same = open.iter().filter(|(k, _)| k.0 == line.name);
                        same.map(|(_, t)| t).any(|t| t == n)
                    };
                    let free = (1..).find(|n| !taken(n)).unwrap_or(1);
                    open.insert(key, free);
                    free
                } else {
                    let number = open.get(&key).copied().unwrap_or(1);
                    closed.push(key);
                    number
                };
                line.set("number", &number.to_string());
            }
            for key in closed {
                open.remove(&key);
            }
        }
    }
}
