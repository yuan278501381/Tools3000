use super::*;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

const MAX_FILES: usize = 512;

#[derive(Clone)]
pub(super) struct Source {
    path: PathBuf,
    name: String,
}

impl Source {
    fn from_hit(hit: &SearchHit) -> Option<Self> {
        let path = Path::new(&hit.path);
        if (hit.result_type != "file" && hit.result_type != "shortcut")
            || hit.is_dir
            || !path.is_absolute()
            || path.file_name()?.to_str()? != hit.name
        {
            return None;
        }
        Some(Self {
            path: path.to_owned(),
            name: hit.name.clone(),
        })
    }
}

#[derive(Default)]
pub(super) struct Selection {
    rows: BTreeMap<usize, Source>,
    anchor: Option<usize>,
}

impl Selection {
    pub(super) fn verified_paths(&self, view: &SearchAppView) -> Option<Vec<String>> {
        self.rows.iter().map(|(&row, file)| {
            let hit = view.hit_at(row)?;
            ((hit.result_type == "file" || hit.result_type == "shortcut")
                && !hit.is_dir
                && file.path == Path::new(&hit.path))
                .then(|| hit.path.clone())
        }).collect()
    }
    pub fn contains(&self, row: usize, hit: &SearchHit) -> bool {
        self.rows
            .get(&row)
            .is_some_and(|file| file.path == Path::new(&hit.path))
    }
    pub fn len(&self) -> usize {
        self.rows.len()
    }
}

pub(super) struct Batch {
    sources: Vec<Source>,
    pub busy: bool,
    errors: Vec<(usize, String)>,
    completed: usize,
}

pub(super) fn valid_leaf(name: &str) -> bool {
    if name.is_empty()
        || name.ends_with([' ', '.'])
        || name.encode_utf16().count() > 255
        || name.chars().any(|c| c < ' ' || r#"\/:*?"<>|"#.contains(c))
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return false;
    }
    !stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

#[derive(Clone)]
struct Plan {
    names: Vec<String>,
    invalid: Vec<usize>,
    changes: usize,
}

fn plan(files: &[Source], text: &str) -> Plan {
    let mut seen = HashSet::new();
    let mut names = vec![];
    let mut invalid = vec![];
    let mut changes = 0;
    // lines() accepts the single trailing newline from a spreadsheet. Interior blanks stay put.
    for (i, line) in text.lines().take(files.len() + 1).enumerate() {
        let mut name = line.to_owned();
        if let Some(file) = files.get(i) {
            let suffix = &file.name[rename_stem_end(&file.name, false)..];
            if !suffix.is_empty()
                && !line
                    .to_ascii_lowercase()
                    .ends_with(&suffix.to_ascii_lowercase())
            {
                name.push_str(suffix);
            }
            let target = file.path.with_file_name(&name);
            if !valid_leaf(line)
                || !valid_leaf(&name)
                || !seen.insert(target.to_string_lossy().to_lowercase())
            {
                invalid.push(i);
            }
            if file.name != name {
                changes += 1;
            }
        }
        names.push(name);
    }
    Plan {
        names,
        invalid,
        changes,
    }
}

pub(super) struct Outcome {
    errors: Vec<(usize, String)>,
    completed: Vec<usize>,
}

fn apply(files: &[Source], names: &[String]) -> Outcome {
    let mut out = Outcome {
        errors: vec![],
        completed: vec![],
    };
    let mut pending = vec![];
    if names.len() != files.len() || files.is_empty() || files.len() > MAX_FILES {
        out.errors.push((
            0,
            std::io::Error::from(std::io::ErrorKind::InvalidInput).to_string(),
        ));
        return out;
    }
    for (i, (source, name)) in files.iter().zip(names).enumerate() {
        if source.name == *name {
            continue;
        }
        if !valid_leaf(name) {
            out.errors.push((
                i,
                std::io::Error::from(std::io::ErrorKind::InvalidInput).to_string(),
            ));
            continue;
        }
        let target = source.path.with_file_name(name);
        let check = || -> std::io::Result<()> {
            let metadata = source.path.symlink_metadata()?;
            if !metadata.is_file() || metadata.is_symlink() {
                return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
            }
            match target.symlink_metadata() {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e),
                Ok(_) => Err(std::io::Error::from_raw_os_error(183)),
            }
        };
        match check() {
            Ok(()) => pending.push((i, target)),
            Err(e) => out.errors.push((i, e.to_string())),
        }
    }
    if !out.errors.is_empty() {
        return out;
    }
    for (i, target) in pending {
        match rename_without_overwrite(&files[i].path, &target) {
            Ok(()) => out.completed.push(i),
            Err(e) => {
                out.errors.push((i, e.to_string()));
                break;
            }
        }
    }
    out
}

impl SearchAppView {
    pub(super) fn select_file_row(&mut self, row: usize, ctrl: bool, shift: bool) {
        let previous = self.selected_idx;
        if !(ctrl || shift) {
            self.selection = Selection::default();
            self.selected_idx = Some(row);
            return;
        }
        let anchor = self.selection.anchor.or(previous).unwrap_or(row);
        let range = anchor.min(row)..=anchor.max(row);
        let mut rows = self.selection.rows.clone();
        if shift && !ctrl {
            rows.clear();
        }
        if rows.is_empty() && ctrl && !shift {
            if let Some(idx) = previous {
                if let Some(src) = self.hit_at(idx).and_then(Source::from_hit) {
                    rows.insert(idx, src);
                }
            }
        }
        if shift && range.clone().count() > MAX_FILES {
            self.action_notice = Some(i18n::t_str("search.selectionLimit"));
            return;
        }
        let indices = if shift { range } else { row..=row };
        for i in indices {
            let Some(src) = self.hit_at(i).and_then(Source::from_hit) else {
                self.action_notice = Some(i18n::t_str("search.selectionLimit"));
                return;
            };
            if !shift && rows.remove(&i).is_some() {
                continue;
            }
            rows.insert(i, src);
        }
        if rows.len() > MAX_FILES {
            self.action_notice = Some(i18n::t_str("search.selectionLimit"));
            return;
        }
        self.action_notice = None;
        self.selected_idx = if rows.contains_key(&row) {
            Some(row)
        } else {
            rows.keys().next_back().copied()
        };
        self.selection = Selection {
            rows,
            anchor: Some(if shift { anchor } else { row }),
        };
    }

    pub(super) fn begin_batch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        let sources: Vec<_> = self.selection.rows.values().cloned().collect();
        if sources
            .iter()
            .enumerate()
            .any(|(i, source)| sources[..i].iter().any(|old| old.path == source.path))
        {
            self.action_notice = Some(i18n::t_str("search.batchInvalid"));
            cx.notify();
            return;
        }
        let lines = sources
            .iter()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        self.batch = Some(Batch {
            sources,
            busy: false,
            errors: vec![],
            completed: 0,
        });
        self.batch_input.update(cx, |input, cx| {
            input.set_value(lines, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn close_batch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.batch.as_ref().is_some_and(|b| b.busy) {
            return;
        }
        if self.batch.take().is_some_and(|b| b.completed > 0) {
            self.selection = Selection::default();
            self.trigger_search(cx);
        }
        self.query_input.update(cx, |st, cx| st.focus(window, cx));
        cx.notify();
    }

    fn submit_batch(&mut self, cx: &mut Context<Self>) {
        let Some(batch) = &mut self.batch else { return };
        if batch.busy || batch.completed != 0 || self.batch_input.read(cx).is_composing() {
            return;
        }
        let plan = plan(&batch.sources, &self.batch_input.read(cx).value());
        if plan.names.len() != batch.sources.len() || !plan.invalid.is_empty() || plan.changes == 0
        {
            return;
        }
        let files = batch.sources.clone();
        let queue = self.async_queue.clone();
        batch.busy = true;
        batch.errors.clear();
        if let Err(err) = std::thread::Builder::new()
            .name("search-rename".into())
            .spawn(move || {
                let outcome = apply(&files, &plan.names);
                Self::push_async(&queue, AsyncUiUpdate::BatchFinished(outcome));
            })
        {
            batch.busy = false;
            batch.errors.push((0, err.to_string()));
        }
        self.ensure_async_pump(cx);
        cx.notify();
    }

    pub(super) fn finish_batch(&mut self, result: Outcome, cx: &mut Context<Self>) {
        if result.errors.is_empty() || self.batch.is_none() {
            self.batch = None;
            self.selection = Selection::default();
            self.restore_query_focus = true;
            self.trigger_search(cx);
            self.action_notice = Some(format!(
                "{} ✓ {}",
                i18n::t_str("search.batchTitle"),
                result.completed.len()
            ));
        } else if let Some(batch) = &mut self.batch {
            batch.busy = false;
            batch.completed = result.completed.len();
            batch.errors = result.errors;
        }
    }

    pub(super) fn render_batch(
        &self,
        batch: &Batch,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let draft = plan(&batch.sources, &self.batch_input.read(cx).value());
        let ready = !batch.busy
            && batch.completed == 0
            && draft.changes > 0
            && draft.names.len() == batch.sources.len()
            && draft.invalid.is_empty();
        let mut preview = v_flex().w_full().gap(spx(5.0));
        for (i, file) in batch.sources.iter().enumerate() {
            let name = draft.names.get(i).map(String::as_str).unwrap_or("");
            let invalid = draft.invalid.contains(&i) || name.is_empty();
            preview = preview.child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(spx(2.0))
                    .text_size(fpx(TYPE_CAPTION))
                    .text_color(pal.text_muted)
                    .child(format!("{}  {}", i + 1, file.path.display()))
                    .child(
                        div()
                            .text_size(fpx(TYPE_BODY))
                            .text_color(if invalid {
                                pal.text_primary
                            } else {
                                pal.accent_text
                            })
                            .child(format!("{}  {}", if invalid { "!" } else { "→" }, name)),
                    ),
            );
        }
        v_flex()
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(pal.paper_bg)
            .child(
                v_flex()
                    .p(spx(14.0))
                    .gap(spx(10.0))
                    .flex_1()
                    .min_h_0()
                    .child(
                        h_dir()
                            .items_center()
                            .gap(spx(12.0))
                            .flex_shrink_0()
                            .justify_between()
                            .child(
                                div()
                                    .min_w_0()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .text_color(pal.text_secondary)
                                    .child(i18n::t_str("search.batchHint")),
                            )
                            .child(format!("{} / {}", draft.names.len(), batch.sources.len())),
                    )
                    .child(
                        h_dir()
                            .flex_1()
                            .min_h_0()
                            .gap(spx(12.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .child(t3k_textarea(&self.batch_input)
                                        .h(gpui_kit::relative(1.0))
                                        .readonly(batch.busy || batch.completed != 0)),
                            )
                            .child(
                                div()
                                    .id("batch-preview")
                                    .flex_1()
                                    .min_w_0()
                                    .min_h_0()
                                    .bg(pal.surface_bg)
                                    .rounded(spx(8.0))
                                    .p(spx(10.0))
                                    .overflow_y_scrollbar()
                                    .child(preview),
                            ),
                    )
                    .when(
                        !draft.invalid.is_empty() || draft.names.len() != batch.sources.len(),
                        |col| col.child(i18n::t_str("search.batchInvalid")),
                    )
                    .when_some(batch.errors.first(), |col, (i, err)| {
                        col.child(format!("✓ {}   ·   #{}  {}", batch.completed, i + 1, err))
                    })
                    .child(
                        h_dir()
                            .gap(spx(8.0))
                            .flex_shrink_0()
                            .justify_end()
                            .child(
                                t3k_button("batch-close", i18n::tr_zh("关闭"), BTN_H_STANDARD)
                                    .outline()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_batch(window, cx)
                                    })),
                            )
                            .when(ready, |row| {
                                row.child(
                                    t3k_button(
                                        "batch-apply",
                                        format!(
                                            "{}  ({})",
                                            i18n::tr_zh_str("重命名"),
                                            draft.changes
                                        ),
                                        BTN_H_STANDARD,
                                    )
                                    .primary()
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.submit_batch(cx)),
                                    ),
                                )
                            })
                            .when(batch.busy, |row| {
                                row.child(Spinner::new().color(pal.accent))
                            }),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(dir: &Path, name: &str) -> Source {
        Source {
            path: dir.join(name),
            name: name.to_owned(),
        }
    }

    #[test]
    fn paste_from_excel_preserves_extensions_and_blank_positions() {
        let root = Path::new(r"C:\Work");
        let files = [
            source(root, "12345.doc"),
            source(root, "ABCDE.png"),
            source(root, "甲乙丙丁.pdf"),
        ];
        let draft = plan(
            &files,
            "张三 20261218 12345.doc\r\n张三 20261219 ABCDE\r\n李四 20261219 甲乙丙丁.pdf\r\n",
        );
        assert_eq!(
            draft.names,
            [
                "张三 20261218 12345.doc",
                "张三 20261219 ABCDE.png",
                "李四 20261219 甲乙丙丁.pdf"
            ]
        );
        assert!(draft.invalid.is_empty());
        assert_eq!(draft.changes, 3);
        let blank = plan(&files, "a\n\nb");
        assert_eq!(blank.invalid, [1]);
        assert_eq!(blank.names[2], "b.pdf");
    }

    #[test]
    fn rejects_unsafe_and_duplicate_targets_per_directory() {
        for bad in [
            "CON.txt", "LPT¹", "x.", "x ", "", "..", "t:x", r"..\d", "a/b", "c*",
        ] {
            assert!(!valid_leaf(bad), "{bad}");
        }
        let root = Path::new(r"C:\Work");
        let mut files = [source(root, "a.txt"), source(root, "b.txt")];
        assert_eq!(plan(&files, "same\nSAME.txt").invalid, [1]);
        files[1] = source(&root.join("more"), "b.txt");
        assert!(plan(&files, "same\nSAME.txt").invalid.is_empty());
    }

    #[test]
    fn existing_target_blocks_the_whole_batch_before_writing() {
        let dir = std::env::temp_dir().join(format!(
            "t3k-rename-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let files = [source(&dir, "a.txt"), source(&dir, "b.txt")];
        for name in ["a.txt", "b.txt", "taken.txt"] {
            std::fs::write(dir.join(name), name).unwrap();
        }
        let conflict = apply(&files, &["new.txt".into(), "taken.txt".into()]);
        assert!(conflict.completed.is_empty());
        assert_eq!(conflict.errors[0].0, 1);
        assert!(rename_without_overwrite(&files[0].path, &dir.join("taken.txt")).is_err());
        assert_eq!(
            std::fs::read_to_string(dir.join("taken.txt")).unwrap(),
            "taken.txt"
        );
        let renamed = apply(&files, &["甲.txt".into(), "乙.txt".into()]);
        assert_eq!(renamed.completed, [0, 1]);
        assert_eq!(
            std::fs::read_to_string(dir.join("甲.txt")).unwrap(),
            "a.txt"
        );
        for name in ["甲.txt", "乙.txt", "taken.txt"] {
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        std::fs::remove_dir(dir).unwrap();
    }
}
