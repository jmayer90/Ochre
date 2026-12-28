//! Groups of layers: one level, each layer naming its group,
//! a group's layers kept together in the stack.

use serde_json::{Value, json};

use super::{Outcome, Session};
use crate::Error;
use crate::document::{Group, MAX_LAYERS};
use crate::history::{Op, Step};

/// What `set_group` changes; `None` leaves a setting as it is.
#[derive(Debug, Default)]
pub(super) struct GroupChange {
    pub name: Option<String>,
    pub visible: Option<bool>,
    pub opacity: Option<u8>,
    pub solo: Option<bool>,
    pub mute: Option<bool>,
    pub open: Option<bool>,
}

impl Session {
    fn check_group(&self, what: &str, group: usize) -> Result<(), Error> {
        let n = self.doc.groups().len();
        if group >= n {
            return Err(Error::invalid(match n {
                0 => format!("{what}: there are no groups; add_group makes one"),
                _ => format!(
                    "{what}: there is no group {group}; groups are 0 to {}",
                    n - 1
                ),
            }));
        }
        Ok(())
    }

    /// Makes a group and puts a layer (the current one by default) in it.
    pub(super) fn add_group(
        &mut self,
        name: Option<String>,
        layer: Option<usize>,
    ) -> Result<Outcome, Error> {
        let index = self.layer_or_current(layer)?;
        let n = self.doc.groups().len();
        if n >= MAX_LAYERS {
            return Err(Error::invalid(format!(
                "a document has at most {MAX_LAYERS} groups"
            )));
        }
        let name = name.unwrap_or_else(|| {
            (n + 1..)
                .map(|k| format!("Group {k}"))
                .find(|k| self.doc.groups().iter().all(|g| &g.name != k))
                .expect("a free name exists")
        });
        let before = self.doc.groups().to_vec();
        let mut after = before.clone();
        after.push(Group::named(name.clone()));
        let mut ops = vec![Op::Groups(Box::new([before, after]))];
        ops.extend(self.regroup_ops(index, Some(n as u16)));
        self.apply("Add group", ops);
        Ok(Outcome {
            summary: self.note_transaction(format!(
                "Added group {n} \"{name}\" with layer {} \"{}\" in it",
                self.layer_position(index, n),
                self.layer_name(self.layer_position(index, n))
            )),
            data: Some(json!({ "group": n })),
            ..Outcome::default()
        })
    }

    /// Where a layer that was at `index` is now: the top of `group`.
    fn layer_position(&self, index: usize, group: usize) -> usize {
        self.doc.group_span(group).map_or(index, |(_, top)| top)
    }

    pub(super) fn set_group(
        &mut self,
        group: usize,
        change: GroupChange,
    ) -> Result<Outcome, Error> {
        self.check_group("set_group", group)?;
        let GroupChange {
            name,
            visible,
            opacity,
            solo,
            mute,
            open,
        } = change;
        if name.is_none()
            && visible.is_none()
            && opacity.is_none()
            && solo.is_none()
            && mute.is_none()
            && open.is_none()
        {
            return Err(Error::invalid(
                "set_group needs at least one of name, visible, opacity, solo, mute or open",
            ));
        }
        // Solo, mute and folding are for now: not undone.
        let g = self.doc.group_mut(group);
        if let Some(s) = solo {
            g.view.solo = s;
        }
        if let Some(m) = mute {
            g.view.mute = m;
        }
        if let Some(o) = open {
            g.open = o;
        }
        let before = self.doc.groups().to_vec();
        let mut after = before.clone();
        let g = &mut after[group];
        if let Some(n) = name {
            g.name = n;
        }
        if let Some(v) = visible {
            g.visible = v;
        }
        if let Some(o) = opacity {
            g.opacity = o;
        }
        if before != after {
            self.apply(
                "Group settings",
                vec![Op::Groups(Box::new([before, after]))],
            );
        }
        let summary = describe_group(group, &self.doc.groups()[group]);
        Ok(Outcome::text(self.note_transaction(summary)))
    }

    /// Removes a group; its layers stay where they are, in no group.
    pub(super) fn delete_group(&mut self, group: usize) -> Result<Outcome, Error> {
        self.check_group("delete_group", group)?;
        let mut ops = Vec::new();
        let mut freed = 0;
        for (i, l) in self.doc.layers().iter().enumerate() {
            let Some(g) = l.props.group else { continue };
            let after = match (g as usize).cmp(&group) {
                std::cmp::Ordering::Less => continue,
                std::cmp::Ordering::Equal => {
                    freed += 1;
                    None
                }
                std::cmp::Ordering::Greater => Some(g - 1),
            };
            let mut props = l.props.clone();
            props.group = after;
            ops.push(Op::LayerProps {
                index: i,
                before: l.props.clone(),
                after: props,
            });
        }
        let before = self.doc.groups().to_vec();
        let mut after = before.clone();
        let removed = after.remove(group);
        ops.push(Op::Groups(Box::new([before, after])));
        self.apply("Delete group", ops);
        Ok(Outcome::text(self.note_transaction(format!(
            "Deleted group {group} \"{}\"; its {freed} layers stay, in no group",
            removed.name
        ))))
    }

    /// The operations that put layer `index` in `group` (or none), moving
    /// it next to the group's other layers, or out of the middle of the
    /// group it leaves, so each group's layers stay together.
    pub(super) fn regroup_ops(&self, index: usize, group: Option<u16>) -> Vec<Op> {
        let before = self.doc.layers()[index].props.clone();
        if before.group == group {
            return Vec::new();
        }
        let mut after = before.clone();
        after.group = group;
        let mut ops = vec![Op::LayerProps {
            index,
            before: before.clone(),
            after,
        }];
        // The span the layer must be beside (joining) or must not be
        // inside (leaving), without the layer itself.
        let span = |g: u16| {
            let members: Vec<usize> = (0..self.doc.layers().len())
                .filter(|&i| i != index && self.doc.layers()[i].props.group == Some(g))
                .collect();
            Some((*members.first()?, *members.last()?))
        };
        let to = match (group, before.group) {
            (Some(g), _) => span(g).and_then(|(bottom, top)| {
                let beside = index == top + 1 || index + 1 == bottom;
                let inside = bottom < index && index < top;
                (!beside && !inside).then_some(if index > top { top + 1 } else { top })
            }),
            (None, Some(old)) => {
                span(old).and_then(|(bottom, top)| (bottom < index && index < top).then_some(top))
            }
            (None, None) => None,
        };
        if let Some(to) = to {
            ops.push(Op::MoveLayer { from: index, to });
            let current = self.doc.current_layer();
            let mut order: Vec<usize> = (0..self.doc.layers().len()).collect();
            let moved = order.remove(index);
            order.insert(to, moved);
            let after = order.iter().position(|&i| i == current).expect("there");
            if after != current {
                ops.push(Op::Select {
                    before: current,
                    after,
                });
            }
        }
        ops
    }

    /// After layer `at` moved: inside another group's layers it joins
    /// that group; away from the rest of its own group it leaves it.
    pub(super) fn settle_moved_layer(&mut self, at: usize) -> Option<Op> {
        let layers = self.doc.layers();
        let props = layers[at].props.clone();
        let group_at = |i: Option<usize>| i.and_then(|i| layers.get(i)).and_then(|l| l.props.group);
        let (below, above) = (group_at(at.checked_sub(1)), group_at(Some(at + 1)));
        let wanted = if below.is_some() && below == above {
            below
        } else if props.group.is_some() && below != props.group && above != props.group {
            let alone = layers
                .iter()
                .enumerate()
                .all(|(i, l)| i == at || l.props.group != props.group);
            if alone { props.group } else { None }
        } else {
            props.group
        };
        if wanted == props.group {
            return None;
        }
        let mut after = props.clone();
        after.group = wanted;
        let op = Op::LayerProps {
            index: at,
            before: props,
            after,
        };
        op.apply(&mut self.doc);
        Some(op)
    }

    /// Records ops already made as one step.
    pub(super) fn record_made(&mut self, label: &str, ops: Vec<Op>) {
        self.record(Step::new(label, ops));
    }

    pub(super) fn groups_json(&self) -> Value {
        self.doc
            .groups()
            .iter()
            .enumerate()
            .map(|(i, g)| {
                json!({
                    "index": i,
                    "name": g.name,
                    "visible": g.visible,
                    "opacity": g.opacity,
                    "open": g.open,
                    "solo": g.view.solo,
                    "mute": g.view.mute,
                    "layers": self.doc.group_span(i).map(|(b, t)| json!([b, t])),
                })
            })
            .collect()
    }
}

fn describe_group(index: usize, g: &Group) -> String {
    let mut text = format!(
        "Group {index} \"{}\": {}, opacity {}",
        g.name,
        if g.visible { "visible" } else { "hidden" },
        g.opacity
    );
    if g.view.solo {
        text.push_str(", soloed");
    }
    if g.view.mute {
        text.push_str(", muted");
    }
    if !g.open {
        text.push_str(", folded");
    }
    text
}
