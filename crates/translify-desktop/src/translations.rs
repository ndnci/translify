//! The Translations tab: every key (rows) in every language (columns), filtered by file,
//! namespace, text and problem, edited in place and saved keeping each file's formatting. Only
//! the visible rows are drawn, so that catalogs of thousands of keys stay fast.

use std::collections::BTreeSet;
use std::ops::Range;

use gpui::{
    App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, KeyBinding, Role, ScrollStrategy, SharedString,
    Subscription, UniformListScrollHandle, Window, actions, div, prelude::*, px, rems, uniform_list,
};
use translify_ai::review::{DEFAULT_MIN_SCORE, ReviewCache};

use crate::grid::{Filter, Grid, LowScores};
use crate::input::{self, TextField};
use crate::project::Notice;
use crate::theme::size;
use crate::ui::{self, badge, button, chip, icon, icon_button};
use crate::workspace::{Edits, Workspace, plural};

actions!(translations, [SelectUp, SelectDown, SelectLeft, SelectRight, EditCell, CopyKey]);

const CONTEXT: &str = "TranslationGrid";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", SelectUp, Some(CONTEXT)),
        KeyBinding::new("down", SelectDown, Some(CONTEXT)),
        KeyBinding::new("left", SelectLeft, Some(CONTEXT)),
        KeyBinding::new("right", SelectRight, Some(CONTEXT)),
        KeyBinding::new("enter", EditCell, Some(CONTEXT)),
        KeyBinding::new(primary!("shift-c"), CopyKey, Some(CONTEXT)),
    ]);
}

/// The height of a row, in rems: every row has it, so that only the visible ones are drawn.
const ROW: f32 = 2.6;
/// The width of the key column, in rems.
const KEY_WIDTH: f32 = 17.;
/// Languages shown at first; the others are a click away.
const FIRST_COLUMNS: usize = 5;

/// The form of the bar under the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    None,
    Add,
    Rename,
    Delete,
}

pub struct TranslationsView {
    workspace: Entity<Workspace>,
    grid_focus: FocusHandle,
    generation: u64,
    grid: Grid,
    low: LowScores,
    filter: Filter,
    /// The logical file chosen, by id: it survives reloads.
    group: Option<String>,
    /// Languages hidden from the grid.
    hidden: BTreeSet<String>,
    /// The rows shown, as indexes of `grid.rows`.
    visible: Vec<usize>,
    edits: Edits,
    /// The selected cell: row of `grid.rows` and language of `grid.languages`.
    selected: Option<(usize, usize)>,
    /// Whether the selected cell is being edited, and whether its text has escaped line breaks.
    editing: Option<bool>,
    search: Entity<TextField>,
    cell: Entity<TextField>,
    key_field: Entity<TextField>,
    value_field: Entity<TextField>,
    form: Form,
    scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Notice> for TranslationsView {}

impl TranslationsView {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> TranslationsView {
        let search = cx.new(|cx| TextField::new("Search keys and values", "Search keys and values", cx).with_icon("search"));
        let cell = cx.new(|cx| TextField::new("Value", "", cx));
        let key_field = cx.new(|cx| TextField::new("Key", "home.title", cx));
        let value_field = cx.new(|cx| TextField::new("Default language's text", "Text in the default language", cx));
        let subscriptions = vec![
            cx.observe(&workspace, |view: &mut TranslationsView, _, cx| view.rebuild(cx)),
            cx.subscribe(&search, |view: &mut TranslationsView, field, _: &input::Changed, cx| {
                view.filter.query = field.read(cx).content.clone();
                view.refilter(cx);
            }),
            cx.subscribe_in(&cell, window, |view: &mut TranslationsView, _, _: &input::Submitted, window, cx| {
                view.commit(cx);
                view.step(1, 0, true, window, cx);
            }),
            cx.subscribe_in(&cell, window, |view: &mut TranslationsView, _, _: &input::Cancelled, window, cx| {
                view.editing = None;
                window.focus(&view.grid_focus, cx);
                cx.notify();
            }),
            cx.subscribe_in(&key_field, window, |view: &mut TranslationsView, _, _: &input::Submitted, window, cx| {
                view.submit_form(window, cx);
            }),
            cx.subscribe_in(&value_field, window, |view: &mut TranslationsView, _, _: &input::Submitted, window, cx| {
                view.submit_form(window, cx);
            }),
        ];
        let mut view = TranslationsView {
            workspace,
            grid_focus: cx.focus_handle(),
            generation: 0,
            grid: Grid::default(),
            low: LowScores::new(),
            filter: Filter::default(),
            group: None,
            hidden: BTreeSet::new(),
            visible: Vec::new(),
            edits: Edits::new(),
            selected: None,
            editing: None,
            search,
            cell,
            key_field,
            value_field,
            form: Form::None,
            scroll: UniformListScrollHandle::new(),
            _subscriptions: subscriptions,
        };
        view.rebuild(cx);
        view
    }

    /// Values typed and not saved.
    pub fn unsaved(&self) -> usize {
        self.edits.len()
    }

    /// Keys of the project.
    pub fn key_count(&self) -> usize {
        self.grid.rows.len()
    }

    /// Builds the grid again when the project was read again.
    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let workspace = self.workspace.read(cx);
        if workspace.generation == self.generation {
            return;
        }
        self.generation = workspace.generation;
        let selected = self.selected.map(|(row, language)| (self.grid.cell(row, language), self.grid.languages[language].clone()));
        let first = self.grid.languages.is_empty();
        self.grid = Grid::build(&workspace.files, &workspace.groups, &workspace.languages);
        let cache = ReviewCache::load(&workspace.root);
        self.low = self.grid.low_scores(&cache, &workspace.config.ai.model, DEFAULT_MIN_SCORE);
        if first {
            self.hidden = self.grid.languages.iter().skip(FIRST_COLUMNS).cloned().collect();
        }
        self.filter.group = self.group.as_ref().and_then(|id| self.grid.groups.iter().position(|group| group.id == *id));
        if self.filter.group.is_none() {
            self.group = None;
        }
        // The selection follows its key; edits stay, keyed by file, key and language.
        self.selected = selected.and_then(|(cell, language)| {
            let row = self.grid.rows.iter().position(|row| self.grid.groups[row.group].id == cell.group && row.key == cell.key)?;
            Some((row, self.grid.languages.iter().position(|known| *known == language)?))
        });
        if self.selected.is_none() {
            self.editing = None;
        }
        self.refilter(cx);
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        self.filter.columns = self.columns();
        self.visible = self.grid.filter(&self.filter, &self.edits, &self.low);
        cx.notify();
    }

    /// The languages shown, as indexes: the default language always.
    fn columns(&self) -> Vec<usize> {
        (0..self.grid.languages.len()).filter(|&index| index == 0 || !self.hidden.contains(&self.grid.languages[index])).collect()
    }

    pub fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.search.read(cx).focus_handle(cx), cx);
    }

    /// Shows `key`: every filter off but a search for it, and its row selected.
    pub fn reveal(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.commit(cx);
        self.group = None;
        self.filter = Filter { query: key.to_owned(), ..Filter::default() };
        self.search.update(cx, |field, cx| field.set_text(key, cx));
        self.refilter(cx);
        match self.visible.iter().position(|&row| self.grid.rows[row].key == key) {
            Some(position) => {
                self.selected = Some((self.visible[position], 0));
                self.scroll.scroll_to_item(position, ScrollStrategy::Center);
                window.focus(&self.grid_focus, cx);
            }
            None => {
                cx.emit(Notice::info(format!("{key} is in no catalog yet: add it with Add a key, or with Add missing keys in Health.")))
            }
        }
        cx.notify();
    }

    /// Edits the cell of `row` in `language`.
    fn start_edit(&mut self, row: usize, language: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() && self.selected != Some((row, language)) {
            self.commit(cx);
        }
        self.selected = Some((row, language));
        let value = self.grid.value(row, language, &self.edits).unwrap_or_default().to_owned();
        let multiline = value.contains('\n');
        let text = if multiline { escape(&value) } else { value };
        self.cell.update(cx, |field, cx| field.set_text(text, cx));
        self.editing = Some(multiline);
        window.focus(&self.cell.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    /// Keeps the value typed in the cell being edited, as an edit not saved yet.
    fn commit(&mut self, cx: &mut Context<Self>) {
        let (Some(multiline), Some((row, language))) = (self.editing.take(), self.selected) else { return };
        let typed = self.cell.read(cx).content.clone();
        let value = if multiline { unescape(&typed) } else { typed };
        let cell = self.grid.cell(row, language);
        let saved = self.grid.rows[row].values[language].as_deref();
        if saved == Some(value.as_str()) || (saved.is_none() && value.is_empty()) {
            self.edits.remove(&cell);
        } else {
            self.edits.insert(cell, value);
        }
        self.refilter(cx);
    }

    /// Moves the selection by rows and columns; with `edit`, edits the new cell.
    fn step(&mut self, rows: isize, columns: isize, edit: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.visible.is_empty() {
            return;
        }
        let shown = self.columns();
        let (position, column) = match self.selected {
            Some((row, language)) => (
                self.visible.iter().position(|&visible| visible == row).unwrap_or(0),
                shown.iter().position(|&shown| shown == language).unwrap_or(0),
            ),
            None => (0, 0),
        };
        let position = position.saturating_add_signed(if self.selected.is_some() { rows } else { 0 }).min(self.visible.len() - 1);
        let column = column.saturating_add_signed(columns).min(shown.len().saturating_sub(1));
        let (row, language) = (self.visible[position], shown.get(column).copied().unwrap_or(0));
        self.scroll.scroll_to_item(position, ScrollStrategy::Top);
        if edit {
            self.start_edit(row, language, window, cx);
        } else {
            self.selected = Some((row, language));
            cx.notify();
        }
    }

    fn select_up(&mut self, _: &SelectUp, window: &mut Window, cx: &mut Context<Self>) {
        let editing = self.editing.is_some();
        self.commit(cx);
        self.step(-1, 0, editing, window, cx);
    }

    fn select_down(&mut self, _: &SelectDown, window: &mut Window, cx: &mut Context<Self>) {
        let editing = self.editing.is_some();
        self.commit(cx);
        self.step(1, 0, editing, window, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.step(0, -1, false, window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.step(0, 1, false, window, cx);
    }

    fn edit_cell(&mut self, _: &EditCell, window: &mut Window, cx: &mut Context<Self>) {
        match self.selected {
            Some((row, language)) => self.start_edit(row, language, window, cx),
            None => self.step(0, 0, true, window, cx),
        }
    }

    fn copy_key(&mut self, _: &CopyKey, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((row, _)) = self.selected {
            let key = self.grid.rows[row].key.clone();
            cx.write_to_clipboard(ClipboardItem::new_string(key.clone()));
            cx.emit(Notice::info(format!("Copied {key}.")));
        }
    }

    /// Writes the edits, keeping each file's formatting.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        self.commit(cx);
        if self.edits.is_empty() {
            return;
        }
        let planned = self.workspace.read(cx).plan_edits(&self.edits);
        let result = planned.and_then(|plan| {
            plan.apply()?;
            Ok(plan.writes.len())
        });
        match result {
            Ok(files) => {
                let values = self.edits.len();
                self.edits.clear();
                self.reload(cx);
                cx.emit(Notice::info(format!("Saved {} in {}.", plural(values, "value", "values"), plural(files, "file", "files"))));
            }
            Err(error) => cx.emit(Notice::error(format!("{error:#}"))),
        }
    }

    fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing = None;
        let count = self.edits.len();
        self.edits.clear();
        window.focus(&self.grid_focus, cx);
        self.refilter(cx);
        cx.emit(Notice::info(format!("Discarded {}.", plural(count, "change", "changes"))));
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.workspace.update(cx, |workspace, cx| {
            workspace.reload();
            cx.notify();
        });
    }

    fn open_form(&mut self, form: Form, window: &mut Window, cx: &mut Context<Self>) {
        self.commit(cx);
        self.form = form;
        match form {
            Form::Add => {
                self.key_field.update(cx, |field, cx| field.set_text("", cx));
                self.value_field.update(cx, |field, cx| field.set_text("", cx));
                window.focus(&self.key_field.read(cx).focus_handle(cx), cx);
            }
            Form::Rename => {
                let key = self.selected.map(|(row, _)| self.grid.rows[row].key.clone()).unwrap_or_default();
                self.key_field.update(cx, |field, cx| field.set_text(key, cx));
                window.focus(&self.key_field.read(cx).focus_handle(cx), cx);
            }
            Form::Delete | Form::None => window.focus(&self.grid_focus, cx),
        }
        cx.notify();
    }

    fn submit_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.key_field.read(cx).content.trim().to_owned();
        let selected =
            self.selected.map(|(row, _)| (self.grid.groups[self.grid.rows[row].group].id.clone(), self.grid.rows[row].key.clone()));
        let (planned, done) = match (self.form, &selected) {
            (Form::Add, _) => {
                let group = self.group.clone().or(selected.as_ref().map(|(group, _)| group.clone()));
                let value = self.value_field.read(cx).content.clone();
                (self.workspace.read(cx).plan_add_key(group.as_deref(), &key, &value), format!("Added {key}."))
            }
            (Form::Rename, Some((group, from))) => {
                // Unsaved values of the key are written first, under its old name.
                (
                    self.save_then(cx).and_then(|()| self.workspace.read(cx).plan_rename_key(group, from, &key)),
                    format!("Renamed {from} to {key}."),
                )
            }
            (Form::Delete, Some((group, from))) => {
                self.edits.retain(|cell, _| !(cell.group == *group && cell.key == *from));
                (self.workspace.read(cx).plan_delete_key(group, from), format!("Deleted {from} from every language."))
            }
            _ => return,
        };
        match planned.and_then(|plan| Ok(plan.apply()?)) {
            Ok(()) => {
                self.form = Form::None;
                self.reload(cx);
                // The key added or renamed is selected and shown.
                if let Some(row) = self.grid.rows.iter().position(|row| row.key == key)
                    && let Some(position) = self.visible.iter().position(|&visible| visible == row)
                {
                    self.selected = Some((row, 0));
                    self.scroll.scroll_to_item(position, ScrollStrategy::Center);
                }
                window.focus(&self.grid_focus, cx);
                cx.emit(Notice::info(done));
            }
            Err(error) => cx.emit(Notice::error(format!("{error:#}"))),
        }
        cx.notify();
    }

    /// Saves the edits, for an action that reads the files again.
    fn save_then(&mut self, cx: &mut Context<Self>) -> anyhow::Result<()> {
        if self.edits.is_empty() {
            return Ok(());
        }
        let plan = self.workspace.read(cx).plan_edits(&self.edits)?;
        plan.apply()?;
        self.edits.clear();
        Ok(())
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = ui::theme(cx).clone();
        let counts = self.grid.group_counts();
        let item = |id: SharedString, selected: bool, label: String, count: usize, icon_name: &'static str| {
            div()
                .id(id)
                .role(Role::ListItem)
                .aria_label(SharedString::from(format!("{label}, {count}")))
                .aria_selected(selected)
                .focusable()
                .tab_stop(true)
                .flex()
                .items_center()
                .gap(rems(0.45))
                .px(rems(0.55))
                .py(rems(0.3))
                .rounded(px(7.))
                .when(selected, |el| el.bg(theme.selection))
                .when(!selected, |el| el.hover(|s| s.bg(theme.hover)))
                .cursor_pointer()
                .focus_visible(|s| s.border_1().border_color(theme.focus))
                .text_size(rems(size::BODY))
                .text_color(theme.text)
                .child(icon(icon_name, 0.9, theme.text_faint))
                .child(div().flex_1().min_w(px(0.)).overflow_hidden().text_ellipsis().whitespace_nowrap().child(label))
                .child(div().text_size(rems(size::SMALL)).text_color(theme.text_muted).child(count.to_string()))
        };
        let files = div()
            .id("files")
            .role(Role::List)
            .aria_label("Translation files")
            .flex()
            .flex_col()
            .gap(px(1.))
            .child(item("file-all".into(), self.filter.group.is_none(), "All files".into(), self.grid.rows.len(), "layers").on_click(
                cx.listener(|view, _, _, cx| {
                    view.group = None;
                    view.filter.group = None;
                    view.filter.namespace = None;
                    view.refilter(cx);
                }),
            ))
            .children(self.grid.groups.iter().enumerate().map(|(index, group)| {
                let id = group.id.clone();
                item(
                    SharedString::from(format!("file-{index}")),
                    self.filter.group == Some(index),
                    group.label.clone(),
                    counts[index],
                    "file",
                )
                .tooltip(ui::tip(group.files.values().cloned().collect::<Vec<_>>().join("\n")))
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.group = Some(id.clone());
                    view.filter.group = Some(index);
                    view.filter.namespace = None;
                    view.refilter(cx);
                }))
            }));
        let namespaces = self.grid.namespaces(self.filter.group);
        let total: usize = namespaces.iter().map(|(_, count)| count).sum();
        let namespace_list = div()
            .id("namespaces")
            .role(Role::List)
            .aria_label("Namespaces")
            .flex()
            .flex_col()
            .gap(px(1.))
            .child(item("namespace-all".into(), self.filter.namespace.is_none(), "All namespaces".into(), total, "squares").on_click(
                cx.listener(|view, _, _, cx| {
                    view.filter.namespace = None;
                    view.refilter(cx);
                }),
            ))
            .children(namespaces.into_iter().enumerate().map(|(index, (name, count))| {
                let chosen = name.clone();
                item(SharedString::from(format!("namespace-{index}")), self.filter.namespace.as_deref() == Some(&name), name, count, "dot")
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.filter.namespace = Some(chosen.clone());
                        view.refilter(cx);
                    }))
            }));
        div()
            .id("translations-sidebar")
            .flex()
            .flex_col()
            .gap(rems(0.6))
            .w(rems(15.))
            .flex_none()
            .p(rems(0.75))
            .border_r_1()
            .border_color(theme.border)
            .bg(theme.surface_alt)
            .overflow_y_scroll()
            .child(ui::label("Files", cx))
            .child(files)
            .child(div().pt(rems(0.4)).child(ui::label("Namespaces", cx)))
            .child(namespace_list)
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let filter_chip =
            |id: &'static str, on: bool, text: &'static str, tip: &'static str, set: fn(&mut Filter), cx: &mut Context<Self>| {
                chip(
                    id,
                    on,
                    text,
                    cx.listener(move |view, _, _, cx| {
                        set(&mut view.filter);
                        view.refilter(cx);
                    }),
                    cx,
                )
                .tooltip(ui::tip(tip))
            };
        let languages = self.grid.languages.iter().enumerate().skip(1).map(|(index, language)| {
            let name = language.clone();
            chip(
                SharedString::from(format!("language-{index}")),
                !self.hidden.contains(language),
                language.clone(),
                cx.listener(move |view, _, _, cx| {
                    if !view.hidden.remove(&name) {
                        view.hidden.insert(name.clone());
                    }
                    view.refilter(cx);
                }),
                cx,
            )
        });
        let languages: Vec<_> = languages.collect();
        div()
            .flex()
            .flex_col()
            .gap(rems(0.5))
            .px(rems(1.))
            .py(rems(0.65))
            .border_b_1()
            .border_color(ui::theme(cx).border)
            .child(
                div().flex().items_center().gap(rems(0.5)).child(div().flex_1().min_w(rems(12.)).child(self.search.clone())).child(
                    button("add-key", "Add a key")
                        .icon("plus")
                        .on_click(cx.listener(|view, _, window, cx| view.open_form(Form::Add, window, cx))),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(rems(0.4))
                    .child(icon("filter", 1., ui::theme(cx).text_faint))
                    .child(filter_chip(
                        "filter-missing",
                        self.filter.missing,
                        "Missing",
                        "Keys a shown language lacks",
                        |f| f.missing = !f.missing,
                        cx,
                    ))
                    .child(filter_chip("filter-empty", self.filter.empty, "Empty", "Keys with an empty value", |f| f.empty = !f.empty, cx))
                    .child(filter_chip(
                        "filter-identical",
                        self.filter.identical,
                        "Identical to source",
                        "Translations equal to the default language's text",
                        |f| f.identical = !f.identical,
                        cx,
                    ))
                    .child(filter_chip(
                        "filter-low",
                        self.filter.low_score,
                        "Low review score",
                        "Translations the last AI review scored below 80",
                        |f| f.low_score = !f.low_score,
                        cx,
                    ))
                    .when(self.grid.languages.len() > 1, |el| {
                        el.child(div().w(rems(0.75))).child(ui::label("Languages", cx)).children(languages)
                    }),
            )
    }

    fn header_row(&self, columns: &[usize], cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = ui::theme(cx).clone();
        div()
            .id("header-row")
            .role(Role::Row)
            .flex()
            .flex_none()
            .h(rems(2.2))
            .items_center()
            .bg(theme.surface_alt)
            .border_b_1()
            .border_color(theme.border)
            .text_size(rems(size::SMALL))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.text_muted)
            .child(div().id("key-header").role(Role::ColumnHeader).w(rems(KEY_WIDTH)).flex_none().px(rems(0.75)).child("Key"))
            .children(columns.iter().map(|&language| {
                let missing = self.grid.rows.iter().filter(|row| row.values[language].is_none()).count();
                let name = self.grid.languages[language].clone();
                let note = if language == 0 {
                    "source".to_owned()
                } else if missing > 0 {
                    format!("{missing} missing")
                } else {
                    "complete".to_owned()
                };
                div()
                    .id(("column-header", language))
                    .role(Role::ColumnHeader)
                    .aria_label(SharedString::from(format!("{name}, {note}")))
                    .flex_1()
                    .min_w(rems(9.))
                    .px(rems(0.75))
                    .flex()
                    .gap(rems(0.4))
                    .border_l_1()
                    .border_color(theme.border)
                    .child(div().text_color(theme.text).child(name))
                    .child(div().font_weight(FontWeight::NORMAL).child(note))
            }))
    }

    /// The rows of `range` of the visible ones.
    fn rows(&self, range: Range<usize>, columns: &[usize], cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let theme = ui::theme(cx).clone();
        range
            .filter_map(|position| {
                let row = *self.visible.get(position)?;
                let data = &self.grid.rows[row];
                let selected_row = self.selected.is_some_and(|(selected, _)| selected == row);
                let dirty_row = self.edits.keys().any(|cell| cell.key == data.key && cell.group == self.grid.groups[data.group].id);
                let key = data.key.clone();
                let cells = columns.iter().map(|&language| {
                    let selected = self.selected == Some((row, language));
                    let value = self.grid.value(row, language, &self.edits);
                    let dirty = self.edits.contains_key(&self.grid.cell(row, language));
                    let low = self.low.contains(&(row, language));
                    let name = &self.grid.languages[language];
                    let label = match value {
                        Some("") => format!("{name}: empty"),
                        Some(value) => format!("{name}: {value}"),
                        None => format!("{name}: missing"),
                    };
                    let content = if selected && self.editing.is_some() {
                        div().flex_1().min_w(px(0.)).child(self.cell.clone()).into_any_element()
                    } else {
                        let (text, color, italic) = match value {
                            Some(value) if !value.trim().is_empty() => (value.replace('\n', " ⏎ "), theme.text, false),
                            Some(_) => ("Empty".to_owned(), theme.warning.fg, true),
                            None => ("Missing".to_owned(), theme.danger.fg, true),
                        };
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_color(color)
                            .when(italic, |el| el.italic())
                            .child(text)
                            .into_any_element()
                    };
                    div()
                        .id(SharedString::from(format!("cell-{row}-{language}")))
                        .role(Role::GridCell)
                        .aria_label(SharedString::from(label))
                        .aria_selected(selected)
                        .flex_1()
                        .min_w(rems(9.))
                        .h_full()
                        .flex()
                        .items_center()
                        .gap(rems(0.35))
                        .px(rems(0.6))
                        .border_l_1()
                        .border_color(theme.border)
                        .cursor_text()
                        .when(selected, |el| el.bg(theme.selection))
                        .when(!selected, |el| el.hover(|s| s.bg(theme.hover)))
                        .when(dirty, |el| {
                            el.child(
                                div()
                                    .id(SharedString::from(format!("dirty-{row}-{language}")))
                                    .size(px(7.))
                                    .flex_none()
                                    .rounded(px(4.))
                                    .bg(theme.accent)
                                    .tooltip(ui::tip("Not saved")),
                            )
                        })
                        .child(content)
                        .when(low, |el| {
                            el.child(
                                badge(theme.warning, "sparkles", "low")
                                    .id(SharedString::from(format!("low-{row}-{language}")))
                                    .tooltip(ui::tip("The last AI review scored this translation below 80")),
                            )
                        })
                        .on_click(cx.listener(move |view, _, window, cx| view.start_edit(row, language, window, cx)))
                });
                Some(
                    div()
                        .id(SharedString::from(format!("row-{row}")))
                        .role(Role::Row)
                        .aria_row_index(position + 1)
                        .w_full()
                        .h(rems(ROW))
                        .flex()
                        .items_center()
                        .border_b_1()
                        .border_color(theme.border)
                        .bg(theme.surface)
                        .text_size(rems(size::BODY))
                        .child(
                            div()
                                .id(SharedString::from(format!("key-{row}")))
                                .role(Role::RowHeader)
                                .aria_label(SharedString::from(key.clone()))
                                .w(rems(KEY_WIDTH))
                                .flex_none()
                                .h_full()
                                .flex()
                                .items_center()
                                .gap(rems(0.35))
                                .px(rems(0.75))
                                .cursor_pointer()
                                .when(selected_row, |el| el.bg(theme.selection))
                                .when(!selected_row, |el| el.hover(|s| s.bg(theme.hover)))
                                .when(dirty_row, |el| el.border_l_2().border_color(theme.accent))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .font_family(crate::assets::CODE_FONT)
                                        .text_size(rems(size::SMALL))
                                        .text_color(theme.text)
                                        .child(key.clone()),
                                )
                                .tooltip(ui::tip(key.clone()))
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.commit(cx);
                                    view.selected = Some((row, view.selected.map_or(0, |(_, language)| language)));
                                    window.focus(&view.grid_focus, cx);
                                    cx.notify();
                                })),
                        )
                        .children(cells)
                        .into_any_element(),
                )
            })
            .collect()
    }

    fn bottom_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = ui::theme(cx).clone();
        let selected =
            self.selected.map(|(row, _)| (self.grid.rows[row].key.clone(), self.grid.groups[self.grid.rows[row].group].label.clone()));
        let form: Option<gpui::AnyElement> = match (self.form, &selected) {
            (Form::Add, _) => Some(
                div()
                    .flex()
                    .items_end()
                    .gap(rems(0.5))
                    .child(
                        div().flex().flex_col().gap(rems(0.25)).w(rems(16.)).child(ui::label("New key", cx)).child(self.key_field.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(rems(0.25))
                            .flex_1()
                            .child(ui::label(format!("Text in {}", self.grid.languages.first().cloned().unwrap_or_default()), cx))
                            .child(self.value_field.clone()),
                    )
                    .child(
                        button("add-confirm", "Add")
                            .primary()
                            .icon("plus")
                            .on_click(cx.listener(|view, _, window, cx| view.submit_form(window, cx))),
                    )
                    .child(
                        button("add-cancel", "Cancel")
                            .ghost()
                            .on_click(cx.listener(|view, _, window, cx| view.open_form(Form::None, window, cx))),
                    )
                    .into_any_element(),
            ),
            (Form::Rename, Some((key, _))) => Some(
                div()
                    .flex()
                    .items_end()
                    .gap(rems(0.5))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(rems(0.25))
                            .flex_1()
                            .child(ui::label(format!("Rename {key} in every language to"), cx))
                            .child(self.key_field.clone()),
                    )
                    .child(
                        button("rename-confirm", "Rename")
                            .primary()
                            .icon("pencil")
                            .on_click(cx.listener(|view, _, window, cx| view.submit_form(window, cx))),
                    )
                    .child(
                        button("rename-cancel", "Cancel")
                            .ghost()
                            .on_click(cx.listener(|view, _, window, cx| view.open_form(Form::None, window, cx))),
                    )
                    .into_any_element(),
            ),
            (Form::Delete, Some((key, _))) => Some(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.5))
                    .child(div().flex_1().text_color(theme.danger.fg).child(format!("Delete {key} from every language of its file?")))
                    .child(
                        button("delete-confirm", "Delete")
                            .danger()
                            .icon("trash")
                            .on_click(cx.listener(|view, _, window, cx| view.submit_form(window, cx))),
                    )
                    .child(
                        button("delete-cancel", "Cancel")
                            .ghost()
                            .on_click(cx.listener(|view, _, window, cx| view.open_form(Form::None, window, cx))),
                    )
                    .into_any_element(),
            ),
            _ => None,
        };
        let count = if self.visible.len() == self.grid.rows.len() {
            plural(self.grid.rows.len(), "key", "keys")
        } else {
            format!("{} of {}", self.visible.len(), plural(self.grid.rows.len(), "key", "keys"))
        };
        div()
            .flex()
            .flex_col()
            .gap(rems(0.5))
            .px(rems(1.))
            .py(rems(0.55))
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.surface_alt)
            .children(form)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.5))
                    .children(selected.map(|(key, file)| {
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.5))
                            .min_w(px(0.))
                            .flex_1()
                            .child(
                                div()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .font_family(crate::assets::CODE_FONT)
                                    .text_size(rems(size::SMALL))
                                    .text_color(theme.text)
                                    .child(key),
                            )
                            .child(ui::small(file, cx))
                            .child(
                                icon_button("copy-key", "copy", "Copy the key (Ctrl+Shift+C)")
                                    .on_click(cx.listener(|view, _, window, cx| view.copy_key(&CopyKey, window, cx))),
                            )
                            .child(
                                icon_button("rename-key", "pencil", "Rename the key in every language")
                                    .on_click(cx.listener(|view, _, window, cx| view.open_form(Form::Rename, window, cx))),
                            )
                            .child(
                                icon_button("delete-key", "trash", "Delete the key from every language")
                                    .on_click(cx.listener(|view, _, window, cx| view.open_form(Form::Delete, window, cx))),
                            )
                    }))
                    .when(self.selected.is_none(), |el| {
                        el.child(
                            div().flex_1().child(ui::small("Click a value to edit it; Enter keeps it and goes down, Escape cancels.", cx)),
                        )
                    })
                    .child(ui::small(count, cx))
                    .when(!self.edits.is_empty(), |el| {
                        el.child(badge(theme.info, "dot", format!("{} not saved", plural(self.edits.len(), "value", "values"))))
                            .child(
                                button("discard", "Discard").ghost().on_click(cx.listener(|view, _, window, cx| view.discard(window, cx))),
                            )
                            .child(
                                button("save", "Save")
                                    .primary()
                                    .icon("save")
                                    .description("Write the values, keeping each file's formatting (Ctrl+S)")
                                    .on_click(cx.listener(|view, _, _, cx| view.save(cx))),
                            )
                    }),
            )
    }
}

impl Focusable for TranslationsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.grid_focus.clone()
    }
}

impl Render for TranslationsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = ui::theme(cx).clone();
        let workspace = self.workspace.read(cx);
        let problem = workspace.catalog_error.clone();
        let empty = workspace.files.is_empty();
        let patterns = workspace.config.translations.files.join(", ");
        let columns = self.columns();
        let body = if let Some(problem) = problem {
            div()
                .p(rems(1.5))
                .child(ui::card(cx).child(ui::heading("The catalogs cannot be read", 2, cx)).child(ui::muted(problem, cx)))
                .into_any_element()
        } else if empty {
            div()
                .p(rems(1.5))
                .child(ui::card(cx).child(ui::heading("No catalog yet", 2, cx)).child(ui::muted(
                    format!("No file matches translations.files ({patterns}). Create one, or change the patterns in Settings."),
                    cx,
                )))
                .into_any_element()
        } else {
            let row_columns = columns.clone();
            let list = uniform_list(
                "translation-rows",
                self.visible.len(),
                cx.processor(move |view: &mut TranslationsView, range: Range<usize>, _, cx| view.rows(range, &row_columns, cx)),
            )
            .track_scroll(&self.scroll)
            .flex_1()
            .min_h(px(0.));
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(0.))
                .child(self.toolbar(cx))
                .child(
                    div()
                        .id("translation-grid")
                        .role(Role::Grid)
                        .aria_label("Translations")
                        .aria_row_count(self.visible.len())
                        .aria_column_count(columns.len() + 1)
                        .key_context(CONTEXT)
                        .track_focus(&self.grid_focus)
                        .on_action(cx.listener(Self::select_up))
                        .on_action(cx.listener(Self::select_down))
                        .on_action(cx.listener(Self::select_left))
                        .on_action(cx.listener(Self::select_right))
                        .on_action(cx.listener(Self::edit_cell))
                        .on_action(cx.listener(Self::copy_key))
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h(px(0.))
                        .bg(theme.surface)
                        .child(self.header_row(&columns, cx))
                        .when(self.visible.is_empty(), |el| {
                            el.child(div().p(rems(1.25)).child(ui::muted("No key matches the search and filters.", cx)))
                        })
                        .child(list),
                )
                .child(self.bottom_bar(cx))
                .into_any_element()
        };
        div().flex().flex_1().min_w(px(0.)).min_h(px(0.)).child(self.sidebar(cx)).child(body)
    }
}

/// A value with line breaks, on one line: `\n` for a break and `\\` for a backslash.
fn escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('\n', "\\n")
}

/// The value of an [`escape`]d text.
fn unescape(text: &str) -> String {
    let mut value = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (c, chars.clone().next()) {
            ('\\', Some('n')) => {
                value.push('\n');
                chars.next();
            }
            ('\\', Some('\\')) => {
                value.push('\\');
                chars.next();
            }
            _ => value.push(c),
        }
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_values_with_line_breaks_on_one_line() {
        let value = "First line\nSecond \\ line";
        assert_eq!(escape(value), "First line\\nSecond \\\\ line");
        assert_eq!(unescape(&escape(value)), value);
        assert_eq!(unescape("a\\b"), "a\\b");
    }
}
