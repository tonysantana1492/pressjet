//! Resolve authored table header names within their logical table before writing tags.

use std::collections::{HashMap, HashSet, VecDeque};
use std::num::NonZeroU32;

use krilla::tagging::TagId;
use serde_json::Value;

use super::tree::{Role, Structure};
use crate::properties::Properties;

pub(super) struct Cell {
    pub row_span: Option<NonZeroU32>,
    pub name: Option<String>,
    headers: Vec<String>,
    resolved: Vec<u32>,
}

pub(crate) fn header_name(value: &Value) -> Option<&str> {
    value.as_str().filter(|name| {
        (1..=64).contains(&name.len())
            && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"_.:-".contains(&byte))
    })
}

impl Cell {
    pub(super) fn read(
        props: Properties,
        role: Option<Role>,
    ) -> Result<Option<Box<Self>>, (&'static str, &'static str)> {
        let row = props.get("rowSpan");
        let name = props.get("tableHeaderId");
        let headers = props.get("headers");
        if row.is_none() && name.is_none() && headers.is_none() {
            return Ok(None);
        }
        if !matches!(role, Some(Role::HeaderCell | Role::Cell)) {
            return Err(("table attributes require a table cell role", ""));
        }
        let row_span = row
            .map(|value| {
                value
                    .as_u64()
                    .filter(|span| (1..=64).contains(span))
                    .and_then(|span| NonZeroU32::new(span as u32))
                    .ok_or(("rowSpan must be an integer from 1 to 64", "/rowSpan"))
            })
            .transpose()?;
        let name = name
            .map(|value| {
                header_name(value)
                    .filter(|_| role == Some(Role::HeaderCell))
                    .map(str::to_owned)
                    .ok_or((
                        "tableHeaderId needs a headerCell role and a valid name",
                        "/tableHeaderId",
                    ))
            })
            .transpose()?;
        let headers = headers
            .map(|value| {
                let invalid = ("headers must list 1 to 64 distinct header names", "/headers");
                let entries = value
                    .as_array()
                    .filter(|entries| (1..=64).contains(&entries.len()))
                    .ok_or(invalid)?;
                let mut seen = HashSet::new();
                entries
                    .iter()
                    .map(|entry| {
                        header_name(entry)
                            .filter(|name| seen.insert(*name))
                            .map(str::to_owned)
                            .ok_or(invalid)
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()?
            .unwrap_or_default();
        Ok(Some(Box::new(Self { row_span, name, headers, resolved: Vec::new() })))
    }

    pub(super) fn references(&self) -> Option<impl Iterator<Item = TagId> + '_> {
        (!self.resolved.is_empty()).then(|| self.resolved.iter().map(|&id| tag_id(id)))
    }
}

pub(super) fn tag_id(id: u32) -> TagId {
    format!("pressjet-table-header-{id}").bytes().into()
}

pub(super) fn resolve(
    structure: &mut [Option<Structure>],
    roots: impl Iterator<Item = u32>,
) -> Result<(), String> {
    if !structure.iter().flatten().any(|entry| entry.table_cell.is_some()) {
        return Ok(());
    }
    let mut names = HashMap::new();
    let mut references = Vec::new();
    let mut pending: Vec<_> = roots.map(|id| (id, None)).collect();
    while let Some((node, table)) = pending.pop() {
        let Some(entry) = structure.get(node as usize).and_then(Option::as_ref) else { continue };
        if entry.role == Some(Role::Artifact) {
            continue;
        }
        let table = if entry.role == Some(Role::Table) { Some(node) } else { table };
        pending.extend(entry.children.iter().map(|&id| (id, table)));
        let Some(cell) = &entry.table_cell else { continue };
        let table = table.ok_or("Table attributes require an enclosing table")?;
        if let Some(name) = cell.name.as_deref()
            && names.insert((table, name), node).is_some()
        {
            return Err("Duplicate table header ID in a table".into());
        }
        if !cell.headers.is_empty() {
            references.push((node, table, cell.headers.as_slice()));
        }
    }

    let edges = references
        .into_iter()
        .map(|(node, table, headers)| {
            let targets = headers
                .iter()
                .map(|header| {
                    names
                        .get(&(table, header.as_str()))
                        .copied()
                        .ok_or("A table header reference must resolve in its own table")
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok::<_, &str>((node, targets))
        })
        .collect::<Result<HashMap<_, _>, _>>()?;

    // Reject cycles without recursively following caller-provided header chains.
    let mut degrees = HashMap::new();
    for &node in edges.keys() {
        degrees.entry(node).or_insert(0usize);
    }
    for targets in edges.values() {
        for target in targets {
            *degrees.entry(*target).or_default() += 1;
        }
    }
    let mut queue: VecDeque<_> =
        degrees.iter().filter_map(|(&node, &count)| (count == 0).then_some(node)).collect();
    let mut visited = 0;
    while let Some(node) = queue.pop_front() {
        visited += 1;
        if let Some(targets) = edges.get(&node) {
            for target in targets {
                let degree = degrees.get_mut(target).ok_or("Invalid table headers")?;
                *degree -= 1;
                if *degree == 0 {
                    queue.push_back(*target);
                }
            }
        }
    }
    if visited != degrees.len() {
        return Err("Table header references contain a cycle".into());
    }
    for (node, targets) in edges {
        let cell = structure[node as usize]
            .as_mut()
            .and_then(|entry| entry.table_cell.as_mut())
            .ok_or("Invalid table cell")?;
        cell.resolved = targets;
    }
    Ok(())
}
