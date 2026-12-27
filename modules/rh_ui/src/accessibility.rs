//! Semantic OS Accessibility Tree (`AccessibilityTreeSnapshot`) & Action Dispatch (`NG-07` / `W5b`)
//! for Screen Readers (Windows UIAutomation / macOS NSAccessibility / Linux AT-SPI2 / Web ARIA)
//! and Zero-Hallucination `rh_ai_guide` Automation.

use crate::display::{ImeCompositionEvent, TextInputAreaRect};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Canonical semantic OS accessibility role for widgets in `UniversalUiRuntime` / `UniversalUiDocument`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AccessibilityRole {
    Window,
    #[default]
    Panel,
    Button,
    CheckBox,
    Slider,
    #[serde(rename = "textbox", alias = "textinput")]
    TextInput,
    Label,
    List,
    ListItem,
    TreeItem,
    Tab,
    MenuItem,
    ProgressBar,
    Dialog,
    #[serde(rename = "livealert", alias = "alert")]
    LiveAlert,
    // Extended NG-07 semantic roles
    Switch,
    ComboBox,
    #[serde(rename = "multiline_textbox")]
    MultilineTextBox,
    TreeGrid,
    ColumnHeader,
    Image,
    Menu,
}

impl AccessibilityRole {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Window => "window",
            Self::Panel => "panel",
            Self::Button => "button",
            Self::CheckBox => "checkbox",
            Self::Slider => "slider",
            Self::TextInput => "textbox",
            Self::Label => "label",
            Self::List => "list",
            Self::ListItem => "listitem",
            Self::TreeItem => "treeitem",
            Self::Tab => "tab",
            Self::MenuItem => "menuitem",
            Self::ProgressBar => "progressbar",
            Self::Dialog => "dialog",
            Self::LiveAlert => "livealert",
            Self::Switch => "switch",
            Self::ComboBox => "combobox",
            Self::MultilineTextBox => "multiline_textbox",
            Self::TreeGrid => "treegrid",
            Self::ColumnHeader => "columnheader",
            Self::Image => "image",
            Self::Menu => "menu",
        }
    }

    pub fn from_role_str(raw: &str) -> Self {
        Self::from_lowercase(&raw.trim().to_ascii_lowercase())
    }

    pub(crate) fn from_lowercase(role: &str) -> Self {
        match role {
            "window" => Self::Window,
            "panel" | "group" | "region" | "div" => Self::Panel,
            "button" => Self::Button,
            "checkbox" | "check" => Self::CheckBox,
            "switch" | "toggle" => Self::Switch,
            "slider" | "spinbutton" => Self::Slider,
            "textinput" | "textbox" | "input" | "searchbox" => Self::TextInput,
            "multiline_textbox" | "textarea" | "richtexteditor" => Self::MultilineTextBox,
            "label" | "text" | "heading" => Self::Label,
            "list" | "listbox" | "virtuallist" => Self::List,
            "listitem" | "option" | "virtualrow" => Self::ListItem,
            "treeitem" | "treerow" => Self::TreeItem,
            "tab" => Self::Tab,
            "menuitem" => Self::MenuItem,
            "progressbar" | "progressring" | "meter" => Self::ProgressBar,
            "dialog" | "alertdialog" | "modal" => Self::Dialog,
            "livealert" | "alert" | "status" | "log" => Self::LiveAlert,
            "combobox" | "select" => Self::ComboBox,
            "treegrid" | "tree" | "grid" => Self::TreeGrid,
            "columnheader" => Self::ColumnHeader,
            "image" | "img" => Self::Image,
            "menu" | "menubar" => Self::Menu,
            _ => Self::Panel,
        }
    }

    pub fn matches_str(self, other: &str) -> bool {
        let low = other.trim().to_ascii_lowercase();
        self.as_str() == low
            || (self == Self::TextInput && (low == "textinput" || low == "input"))
            || (self == Self::LiveAlert && (low == "alert" || low == "status"))
            || (self == Self::CheckBox && low == "check_box")
    }
}

impl fmt::Display for AccessibilityRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl PartialEq<&str> for AccessibilityRole {
    fn eq(&self, other: &&str) -> bool {
        self.matches_str(other)
    }
}

impl PartialEq<str> for AccessibilityRole {
    fn eq(&self, other: &str) -> bool {
        self.matches_str(other)
    }
}

/// Computes a deterministic non-zero 64-bit semantic `node_id` from a DOM/widget string ID.
pub fn stable_accessibility_node_id(dom_id: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in dom_id.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    if hash == 0 { 1 } else { hash }
}

/// Semantic OS Accessibility action dispatched from Assistive Technology / Screen Readers / Keyboard navigation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AccessibilityAction {
    Focus,
    Blur,
    Invoke,
    Toggle,
    SetValue { value: String },
    SetNumericValue { value: f32 },
    Increment,
    Decrement,
    FocusNext,
    FocusPrev,
}

/// Result receipt returned by `perform_accessibility_action`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AccessibilityActionResult {
    pub handled: bool,
    pub node_id: u64,
    pub dom_id: String,
    pub focused_node_id: Option<u64>,
    pub focused_dom_id: Option<String>,
    pub dispatched_command: Option<String>,
    pub value: Option<String>,
    pub numeric_value: Option<f32>,
    pub checked: Option<bool>,
    pub tree_revision: u64,
}

/// Immutable text in the duplicate fields of a frame snapshot. Small UTF-8 values
/// live directly in the descriptor. Long values remain full, even after a frame
/// is retained or the source document is replaced.
#[derive(Clone, Debug, Deserialize)]
#[serde(from = "String")]
pub struct UiSnapshotText(SnapshotStorage);

#[derive(Clone)]
enum SnapshotStorage {
    Inline(arrayvec::ArrayString<15>),
    Long(std::sync::Arc<str>),
    NodeId(crate::compositor::UiNodeSnapshot),
    GuideId(crate::compositor::UiNodeSnapshot),
    Text(crate::compositor::UiNodeSnapshot),
}

// A diagnostic dump of one text field must never print an entire render node.
impl fmt::Debug for SnapshotStorage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl SnapshotStorage {
    fn as_str(&self) -> &str {
        match self {
            Self::Inline(s) => s.as_str(),
            Self::Long(s) => s,
            Self::NodeId(n) => &n.id,
            Self::GuideId(n) => &n.guide_id,
            Self::Text(n) => n.text.as_deref().expect("immutable text alias"),
        }
    }
}

impl From<&str> for UiSnapshotText {
    fn from(s: &str) -> Self {
        Self(match arrayvec::ArrayString::from(s) {
            Ok(short) => SnapshotStorage::Inline(short),
            Err(_) => SnapshotStorage::Long(s.into()),
        })
    }
}
impl From<String> for UiSnapshotText {
    fn from(s: String) -> Self {
        s.as_str().into()
    }
}
impl Default for UiSnapshotText {
    fn default() -> Self {
        "".into()
    }
}
impl UiSnapshotText {
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    // Use the exact published value. Explicit aria labels and placeholders
    // that differ from node text remain independently owned.
    pub(crate) fn for_node(node: &crate::compositor::UiNodeSnapshot, value: &str) -> Self {
        Self(match arrayvec::ArrayString::from(value) {
            Ok(short) => SnapshotStorage::Inline(short),
            Err(_) if node.id == value => SnapshotStorage::NodeId(node.clone()),
            Err(_) if node.guide_id == value => SnapshotStorage::GuideId(node.clone()),
            Err(_) if node.text.as_deref() == Some(value) => SnapshotStorage::Text(node.clone()),
            Err(_) => SnapshotStorage::Long(value.into()),
        })
    }

    pub(crate) fn detach_node(&mut self) {
        if !matches!(
            self.0,
            SnapshotStorage::Inline(_) | SnapshotStorage::Long(_)
        ) {
            *self = self.as_str().into();
        }
    }
}
impl std::ops::Deref for UiSnapshotText {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}
impl AsRef<str> for UiSnapshotText {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}
impl<T: AsRef<str> + ?Sized> PartialEq<T> for UiSnapshotText {
    fn eq(&self, rhs: &T) -> bool {
        self.as_str() == rhs.as_ref()
    }
}
// Layout and guide tables also look up these keys by borrowed str. Both
// storage forms must hash and compare by their entire UTF-8 contents.
impl Eq for UiSnapshotText {}
impl std::borrow::Borrow<str> for UiSnapshotText {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}
impl std::hash::Hash for UiSnapshotText {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::hash::Hash::hash(self.as_str(), state);
    }
}
impl fmt::Display for UiSnapshotText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
impl Serialize for UiSnapshotText {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

/// Complete semantic accessibility descriptor for an active UI widget or virtualized row/header.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AccessibilityNode {
    pub node_id: u64,
    pub dom_id: String,
    pub role: AccessibilityRole,
    pub name: String,
    pub value: Option<String>,
    pub description: Option<String>,
    /// Physical pixel bounds `[x, y, width, height]` (`bounds * dpi_scale`).
    pub bounds_px: [f32; 4],
    pub focusable: bool,
    pub focused: bool,
    pub disabled: bool,
    pub checked: Option<bool>,
    pub numeric_value: Option<f32>,
    pub numeric_min: Option<f32>,
    pub numeric_max: Option<f32>,
    pub parent_id: Option<u64>,
    pub children_ids: Vec<u64>,

    // Extended NG-07 & `rh_ai_guide` fields preserved for 100% backward compatibility
    #[serde(default)]
    pub id: UiSnapshotText,
    #[serde(default)]
    pub guide_id: UiSnapshotText,
    #[serde(default)]
    pub stable_ref: UiSnapshotText,
    #[serde(default)]
    pub parent_dom_id: Option<UiSnapshotText>,
    #[serde(default)]
    pub children_dom_ids: Vec<String>,
    #[serde(default)]
    pub label: UiSnapshotText,
    #[serde(default)]
    pub expanded: Option<bool>,
    #[serde(default)]
    pub selected: Option<bool>,
    #[serde(default)]
    pub actions: Vec<String>,
    /// Screen-space logical DP bounds `[x, y, width, height]`.
    #[serde(default)]
    pub bounds: [f32; 4],
    /// Alias of `bounds_px` (`bounds * dpi_scale`).
    #[serde(default)]
    pub physical_bounds: [f32; 4],
}

/// Frame-coherent semantic OS accessibility snapshot exported from `UniversalUiRuntime` / `UniversalUiDocument`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AccessibilityTreeSnapshot {
    pub tree_revision: u64,
    pub focused_node_id: Option<u64>,
    pub live_announcements: Vec<String>,
    pub nodes: Vec<AccessibilityNode>,

    // Extended NG-07 & IME telemetry fields preserved for 100% backward compatibility
    #[serde(default)]
    pub frame_index: u64,
    #[serde(default)]
    pub active_locale: String,
    #[serde(default)]
    pub dpi_scale: f32,
    #[serde(default)]
    pub focused_id: Option<String>,
    #[serde(default)]
    pub ime_area: Option<TextInputAreaRect>,
    #[serde(default)]
    pub ime_composition: Option<ImeCompositionEvent>,
    #[serde(default)]
    pub root_ids: Vec<String>,
}

impl AccessibilityTreeSnapshot {
    pub fn find_by_node_id(&self, node_id: u64) -> Option<&AccessibilityNode> {
        self.nodes.iter().find(|n| n.node_id == node_id)
    }

    pub fn find_by_id(&self, id: &str) -> Option<&AccessibilityNode> {
        self.nodes
            .iter()
            .find(|n| n.dom_id == id || n.id == id || n.guide_id == id || n.stable_ref == id)
    }

    pub fn find_by_role(&self, role: &str) -> Vec<&AccessibilityNode> {
        self.nodes
            .iter()
            .filter(|n| n.role.matches_str(role))
            .collect()
    }

    pub fn focusable_nodes(&self) -> Vec<&AccessibilityNode> {
        self.nodes
            .iter()
            .filter(|n| n.focusable && !n.disabled)
            .collect()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_string())
    }
}
