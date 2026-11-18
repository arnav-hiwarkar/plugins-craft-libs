#![allow(missing_docs)]

use craft_behavior::Monitor;
use craft_behavior::placement::{Defaults, Placement, place};

use crate::Button;
use crate::list::{WindowId, WindowList};
use crate::policy::{CaptionFamily, Captions, Frame, Os, Runtime, WindowKind, tool_frame};

const MAX_TEXT: usize = 120;
const PALETTE_INSET: f32 = 16.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owner {
    pub id: String,
    pub name: String,
}

impl Owner {
    pub fn new(id: &str, name: &str) -> Owner {
        Owner { id: id.to_string(), name: clean(name) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Surface {
    Palette,
    Floating,
    Modal,
    Fullscreen,
    Topmost,
    Overlay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stack {
    Normal,
    Palette,
    Modal,
    Topmost,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub kind: WindowKind,
    pub frame: Frame,
    pub stack: Stack,
    pub taskbar: bool,
    pub title: String,
    pub title_bar: bool,
    pub click_through: bool,
    pub blocks_app: bool,
    pub saves_placement: bool,
}

pub struct Around<'a> {
    pub parent: &'a Placement,
    pub monitors: &'a [Monitor],
    pub cascade_step: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By<'a> {
    Plugin(&'a str),
    Host,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotOwned;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginWindow {
    owner: Owner,
    key: String,
    title: String,
    surface: Surface,
}

impl PluginWindow {
    pub fn new(owner: Owner, key: &str, title: &str, surface: Surface) -> PluginWindow {
        PluginWindow { owner, key: key.to_string(), title: clean(title), surface }
    }

    pub fn owner(&self) -> &Owner {
        &self.owner
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn surface(&self) -> Surface {
        self.surface
    }

    pub fn label(&self) -> String {
        if self.title.is_empty() { self.owner.name.clone() } else { format!("{} — {}", self.title, self.owner.name) }
    }

    pub fn placement_key(&self) -> String {
        format!("plugin/{}/{}", self.owner.id, self.key)
    }

    pub fn plan(&self, app: &Frame, os: Os, runtime: Runtime) -> Plan {
        let base = Plan {
            kind: WindowKind::Dialog,
            frame: app.clone(),
            stack: Stack::Normal,
            taskbar: true,
            title: self.label(),
            title_bar: true,
            click_through: false,
            blocks_app: false,
            saves_placement: true,
        };
        match self.surface {
            Surface::Palette => Plan { kind: WindowKind::Tool, frame: tool_frame(os, runtime), stack: Stack::Palette, taskbar: false, ..base },
            Surface::Floating => base,
            Surface::Modal => Plan { frame: close_only(app), stack: Stack::Modal, taskbar: false, blocks_app: true, saves_placement: false, ..base },
            Surface::Fullscreen => Plan { saves_placement: false, ..base },
            Surface::Topmost => Plan { stack: Stack::Topmost, ..base },
            Surface::Overlay => Plan {
                kind: WindowKind::Tool,
                frame: bare(os, runtime),
                stack: Stack::Topmost,
                taskbar: false,
                title_bar: false,
                click_through: true,
                saves_placement: false,
                ..base
            },
        }
    }

    pub fn place(&self, saved: Option<&Placement>, around: &Around<'_>, defaults: &Defaults) -> Placement {
        let monitors = around.monitors;
        let home = parent_monitor(around.parent, monitors, defaults);
        let on = home.and_then(|i| monitors.get(i));
        let parent = around.parent;
        let size = defaults.size;
        let wanted = |position_px: Option<[i32; 2]>| {
            let mut p = Placement::new(size, on.map_or(1.0, |m| m.scale));
            p.position_px = position_px;
            p.monitor = on.map(|m| m.key.clone());
            p
        };
        let step = px(around.cascade_step * parent.scale);
        let scale = on.map_or(1.0, |m| m.scale);
        let [pw, ph] = parent.normal.size;
        match (self.surface, saved) {
            (Surface::Palette | Surface::Floating | Surface::Topmost, Some(saved)) => place(Some(saved), monitors, home, defaults),
            (Surface::Palette, None) => {
                let inset = PALETTE_INSET * parent.scale;
                let at = parent.position_px.map(|[x, y]| [x + px(pw * parent.scale - size[0] * scale - inset), y + px(inset)]);
                place(Some(&wanted(at)), monitors, home, defaults)
            }
            (Surface::Floating | Surface::Topmost, None) => {
                place(Some(&wanted(parent.position_px.map(|[x, y]| [x + step, y + step]))), monitors, home, defaults)
            }
            (Surface::Modal, _) => {
                let at = parent
                    .position_px
                    .map(|[x, y]| [x + px((pw * parent.scale - size[0] * scale) / 2.0), y + px((ph * parent.scale - size[1] * scale) / 2.0)]);
                place(Some(&wanted(at)), monitors, home, defaults)
            }
            (Surface::Fullscreen, _) => {
                let mut p = wanted(on.map(|m| m.pos_px).or(parent.position_px));
                p.fullscreen = true;
                place(Some(&p), monitors, home, &defaults.clone().with_restore_fullscreen(true))
            }
            (Surface::Overlay, _) => {
                let Some(m) = on else { return place(None, monitors, home, defaults) };
                let mut p = Placement::new(m.size_px.map(|v| v as f32 / scale), scale);
                p.position_px = Some(m.pos_px);
                p.normal.pos = m.pos_px.map(|v| v as f32 / scale);
                p.monitor = Some(m.key.clone());
                p
            }
        }
    }
}

fn px(v: f32) -> i32 {
    v.round() as i32
}

fn parent_monitor(parent: &Placement, monitors: &[Monitor], defaults: &Defaults) -> Option<usize> {
    let key = place(Some(parent), monitors, None, defaults).monitor;
    key.and_then(|k| monitors.iter().position(|m| m.key == k)).or_else(|| (!monitors.is_empty()).then_some(0))
}

fn close_only(app: &Frame) -> Frame {
    match app {
        Frame::Integrated(c) => {
            let keep = |side: &[Button]| side.iter().copied().filter(|b| *b == Button::Close).collect();
            Frame::Integrated(Captions { family: c.family, layout: crate::Layout { left: keep(&c.layout.left), right: keep(&c.layout.right) } })
        }
        other => other.clone(),
    }
}

fn bare(os: Os, runtime: Runtime) -> Frame {
    match tool_frame(os, runtime) {
        Frame::Native => Frame::Native,
        Frame::Integrated(c) => Frame::Integrated(c),
        Frame::Inset(_) => {
            Frame::Integrated(Captions { family: CaptionFamily::Generic, layout: crate::Layout { left: Vec::new(), right: Vec::new() } })
        }
    }
}

fn clean(text: &str) -> String {
    let spaced: String =
        text.chars().map(|c| if c.is_control() || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}') { ' ' } else { c }).collect();
    spaced.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_TEXT).collect::<String>().trim_end().to_string()
}

#[derive(Default)]
pub struct PluginWindows {
    list: WindowList<PluginWindow>,
}

impl PluginWindows {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn open(&mut self, window: PluginWindow) -> WindowId {
        match self.list.find(|w| w.owner.id == window.owner.id && w.key == window.key) {
            Some(id) => id,
            None => self.list.open(window),
        }
    }

    pub fn get(&self, id: WindowId) -> Option<&PluginWindow> {
        self.list.get(id)
    }

    pub fn owns(&self, id: WindowId, plugin: &str) -> bool {
        self.list.get(id).is_some_and(|w| w.owner.id == plugin)
    }

    pub fn set_title(&mut self, id: WindowId, by: By<'_>, title: &str) -> Result<(), NotOwned> {
        self.check(id, by)?;
        let window = self.list.get_mut(id).ok_or(NotOwned)?;
        window.title = clean(title);
        Ok(())
    }

    pub fn close(&mut self, id: WindowId, by: By<'_>) -> Result<PluginWindow, NotOwned> {
        self.check(id, by)?;
        self.list.close(id).map(|closed| closed.data).ok_or(NotOwned)
    }

    pub fn close_plugin(&mut self, plugin: &str) -> Vec<WindowId> {
        let ids: Vec<WindowId> = self.list.iter().filter(|(_, w)| w.owner.id == plugin).map(|(id, _)| id).collect();
        for id in &ids {
            self.list.close(*id);
        }
        ids
    }

    pub fn iter(&self) -> impl Iterator<Item = (WindowId, &PluginWindow)> {
        self.list.iter()
    }

    fn check(&self, id: WindowId, by: By<'_>) -> Result<(), NotOwned> {
        let allowed = match by {
            By::Host => self.list.contains(id),
            By::Plugin(plugin) => self.owns(id, plugin),
        };
        if allowed { Ok(()) } else { Err(NotOwned) }
    }
}
