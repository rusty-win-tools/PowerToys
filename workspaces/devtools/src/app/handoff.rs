use super::*;
use tools::FileInput;

fn accepts(destination: &Tool, out: &Output) -> bool {
    if let Some(file) = &out.binary {
        return destination.input == Input::TextOrFile && file.len() <= tools::FILE_LIMIT;
    }
    match destination.input {
        Input::None => false,
        Input::Optional => out.text.len() <= 256,
        _ => out.text.len() <= EDIT_LIMIT,
    }
}

fn transfer(desk: &mut Desk, source: &Tool, out: &Output) {
    if let Some(bytes) = &out.binary {
        desk.request.file = Some(FileInput {
            name: format!("{}.{}", source.id, out.extension),
            data: bytes.clone(),
        });
        desk.edited();
    } else {
        desk.request.file = None;
        desk.replace(out.text.clone(), false);
    }
}

impl DevTools {
    pub(super) fn destination_picker(
        &mut self,
        ctx: &Context,
        query: &mut String,
        focus: &mut bool,
        file: Option<&std::path::Path>,
    ) -> bool {
        let (title, detail, result) = if let Some(path) = file {
            ("Open file with a tool", path.display().to_string(), None)
        } else {
            let Some(source) = self.current else {
                return true;
            };
            let Some(out) = self.desks[source.id].output.as_ref() else {
                return true;
            };
            let kind = if out.binary.is_some() {
                "raw bytes"
            } else {
                "text"
            };
            (
                "Send to another tool",
                format!(
                    "{} · {} of {kind} · Stays in memory",
                    source.name,
                    pulse_ui::bytes(out.size() as u64)
                ),
                Some((source, out)),
            )
        };
        let mut chosen = None;
        let t = self.shell.t;
        let dismiss = pulse_ui::dialog(ctx, t, title, |ui| {
            ui.add(Label::new(pulse_ui::small(t, &detail)).truncate())
                .on_hover_text(detail);
            let previous = query.clone();
            let response = ui.add(
                TextEdit::singleline(query)
                    .desired_width(f32::INFINITY)
                    .hint_text("Find a destination")
                    .margin(8),
            );
            if std::mem::take(focus) {
                response.request_focus();
            }
            if query.len() > 256 {
                query.clone_from(&previous);
            }
            let enter = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let mut scroll = ScrollArea::vertical()
                .id_salt("destinations")
                .max_height((ctx.content_rect().height() - 256.).clamp(136., 364.));
            if *query != previous {
                scroll = scroll.vertical_scroll_offset(0.);
            }
            scroll.show(ui, |ui| {
                let mut found = false;
                for (group, tool) in tools::catalog() {
                    let compatible = match result {
                        Some((source, out)) => tool.id != source.id && accepts(tool, out),
                        None => matches!(tool.input, Input::Text | Input::TextOrFile),
                    };
                    if !compatible || !tool.matches(group, query) {
                        continue;
                    }
                    let kind = match (file, tool.input) {
                        (Some(_), Input::TextOrFile) => "File · 16 MiB",
                        (Some(_), _) => "UTF-8 · 128 KiB",
                        (None, _) => NAV[group].1,
                    };
                    let row = [(tool.name, 0.62, Align::Min), (kind, 0.38, Align::Max)];
                    if pulse_ui::row(ui, t, &row, false, false).clicked() || (enter && !found) {
                        chosen = Some(tool);
                    }
                    found = true;
                }
                if !found {
                    ui.label("No compatible tools. Try a different keyword.");
                }
            });
            ui.button("Cancel").clicked() || chosen.is_some()
        });
        if let Some(target) = chosen {
            if let Some(path) = file {
                self.handle(ctx, Action::Activate(target));
                self.handle(ctx, Action::Dropped(path.to_owned()));
            } else if self
                .desks
                .get(target.id)
                .is_some_and(|desk| desk.request.file.is_some() || !desk.request.text.is_empty())
            {
                self.prompt = Some(Prompt::SendTo(target));
            } else {
                self.send_to(ctx, target);
            }
            ctx.request_repaint();
        }
        dismiss
    }

    pub(super) fn send_to(&mut self, ctx: &Context, target: &'static Tool) {
        let Some(source) = self.current else {
            return;
        };
        let Some(out) = self.desks[source.id].output.clone() else {
            return;
        };
        if !accepts(target, &out) {
            return;
        }
        let destination = self
            .desks
            .entry(target.id)
            .or_insert_with(|| Desk::new(target, false));
        if out.binary.is_none() {
            editor::reset_input(ctx, target, false);
        }
        transfer(destination, source, &out);
        self.current = Some(target);
        self.shell.notice(format!(
            "Received from {}. Check options and run when ready.",
            source.name
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(id: &str) -> &'static Tool {
        tools::catalog().find(|(_, tool)| tool.id == id).unwrap().1
    }

    #[test]
    fn decoded_binary_routes_only_to_file_tools_and_preserves_their_text() {
        let source = tool("base64-file");
        let mut r = source.request(false);
        r.options[0] = "Decode".into();
        r.text = "AP8=".into();
        let result = source.run(&r).unwrap();
        assert!(!accepts(tool("json"), &result));
        let target = tool("hex-view");
        assert!(accepts(target, &result));
        let mut desk = Desk::new(target, true);
        transfer(&mut desk, source, &result);
        assert_eq!(desk.request.text, target.sample);
        assert!(target.run(&desk.request).unwrap().text.contains("00 FF"));
    }

    #[test]
    fn handoff_updates_only_the_primary_comparison_input() {
        let source = tool("json");
        let output = source.run(&source.request(true)).unwrap();
        let target = tool("json-diff");
        let mut desk = Desk::new(target, true);
        let secondary = desk.request.second.clone();
        transfer(&mut desk, source, &output);
        assert_eq!(desk.request.second, secondary);
        assert_eq!(desk.request.text, output.text);
        assert!(target.run(&desk.request).is_ok());
    }
}
