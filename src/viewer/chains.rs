//! Structured reasoning-chains explorer (LearnHarness's Chains view).

use gpui::prelude::*;
use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, HighlightStyle, MouseButton, MouseDownEvent,
    SharedString, Stateful, StyledText, div, list, px,
};

use super::{ChainRow, ContextMenuTarget, TOOLBAR_HEIGHT, Viewer};
use crate::assets::Icon;
use crate::graph_view::Role;
use crate::state::ViewMode;
use crate::theme::{region_hue, with_alpha};
use crate::ui::{
    self, GAP, TEXT_BASE, TEXT_SM, TEXT_XS, badge, card, dot, icon, icon_button, label, tooltip, u,
};

impl Viewer {
    pub(super) fn rebuild_chain_rows(&mut self) {
        let mut rows = std::mem::take(&mut self.chain_rows);
        rows.clear();

        let searching = self.searching();
        let filter_selected = self.chains_only_selected && self.selected.is_some();

        let matches_chain = |ci: usize| -> bool {
            let chain = &self.graph.chains[ci];
            if filter_selected && self.highlight.chains[ci] == Role::None {
                return false;
            }
            if searching
                && !self.hit_by_node.contains_key(&chain.conclusion)
                && !chain
                    .premises
                    .iter()
                    .any(|p| self.hit_by_node.contains_key(p))
            {
                return false;
            }
            true
        };

        let mut by_chat: Vec<Vec<usize>> = vec![Vec::new(); self.graph.chats.len()];
        let mut orphan_chains: Vec<usize> = Vec::new();
        let mut total = 0usize;
        for ci in 0..self.graph.chains.len() {
            if !matches_chain(ci) {
                continue;
            }
            total += 1;
            let concl = self.graph.chains[ci].conclusion;
            match self.graph.nodes[concl].chats.first().copied() {
                Some(c) => by_chat[c].push(ci),
                None => orphan_chains.push(ci),
            }
        }
        self.chains_total = total;

        let auto_expand_groups = self.searching() || filter_selected;
        for (c, chains) in by_chat.into_iter().enumerate() {
            if chains.is_empty() {
                continue;
            }
            let count = chains.len();
            rows.push(ChainRow::Chat {
                chat: Some(c),
                count,
            });
            if auto_expand_groups || !self.chain_chats_collapsed[c] {
                for chain in chains {
                    rows.push(ChainRow::Chain {
                        chain,
                        expanded: self.chains_detailed || self.expanded_chains.contains(&chain),
                    });
                }
            }
        }
        if !orphan_chains.is_empty() {
            let orphan_slot = self.graph.chats.len();
            let count = orphan_chains.len();
            rows.push(ChainRow::Chat { chat: None, count });
            if auto_expand_groups || !self.chain_chats_collapsed[orphan_slot] {
                for chain in orphan_chains {
                    rows.push(ChainRow::Chain {
                        chain,
                        expanded: self.chains_detailed || self.expanded_chains.contains(&chain),
                    });
                }
            }
        }

        self.chain_cursor = self.chain_cursor.min(rows.len().saturating_sub(1));
        self.chain_list.reset(rows.len());
        self.chain_rows = rows;
    }

    pub(super) fn move_chain_cursor(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.chain_rows.is_empty() {
            return;
        }
        let last = self.chain_rows.len() as isize - 1;
        self.chain_cursor = (self.chain_cursor as isize + delta).clamp(0, last) as usize;
        self.chain_list.scroll_to_reveal_item(self.chain_cursor);
        cx.notify();
    }

    pub(super) fn expand_chain_cursor(&mut self, cx: &mut Context<Self>) {
        let Some(&row) = self.chain_rows.get(self.chain_cursor) else {
            return;
        };
        match row {
            ChainRow::Chat { chat, .. } => {
                let slot = chat.unwrap_or(self.graph.chats.len());
                if self.chain_chats_collapsed[slot] {
                    self.chain_chats_collapsed[slot] = false;
                    self.rebuild_chain_rows();
                } else if self.chain_cursor + 1 < self.chain_rows.len() {
                    self.chain_cursor += 1;
                    self.chain_list.scroll_to_reveal_item(self.chain_cursor);
                }
                cx.notify();
            }
            ChainRow::Chain { chain, expanded } => {
                if !expanded {
                    self.expanded_chains.insert(chain);
                    self.rebuild_chain_rows();
                    self.chain_list.scroll_to_reveal_item(self.chain_cursor);
                    cx.notify();
                }
            }
        }
    }

    pub(super) fn collapse_chain_cursor(&mut self, cx: &mut Context<Self>) {
        let Some(&row) = self.chain_rows.get(self.chain_cursor) else {
            return;
        };
        match row {
            ChainRow::Chat { chat, .. } => {
                let slot = chat.unwrap_or(self.graph.chats.len());
                if !self.chain_chats_collapsed[slot] {
                    self.chain_chats_collapsed[slot] = true;
                    self.rebuild_chain_rows();
                    if let Some(ix) = self
                        .chain_rows
                        .iter()
                        .position(|r| matches!(*r, ChainRow::Chat { chat: c, .. } if c == chat))
                    {
                        self.chain_cursor = ix;
                        self.chain_list.scroll_to_reveal_item(ix);
                    }
                    cx.notify();
                }
            }
            ChainRow::Chain { chain, expanded } => {
                if expanded && !self.chains_detailed {
                    self.expanded_chains.remove(&chain);
                    self.rebuild_chain_rows();
                    self.chain_list.scroll_to_reveal_item(self.chain_cursor);
                    cx.notify();
                } else if let Some(parent) = self.chain_rows[..self.chain_cursor]
                    .iter()
                    .rposition(|r| matches!(r, ChainRow::Chat { .. }))
                {
                    self.chain_cursor = parent;
                    self.chain_list.scroll_to_reveal_item(parent);
                    cx.notify();
                }
            }
        }
    }

    pub(super) fn toggle_chain_cursor(&mut self, cx: &mut Context<Self>) {
        let Some(&row) = self.chain_rows.get(self.chain_cursor) else {
            return;
        };
        match row {
            ChainRow::Chat { .. } => self.activate_chain_row(self.chain_cursor, cx),
            ChainRow::Chain { chain, .. } => self.toggle_chain_expanded(chain, cx),
        }
    }

    pub(super) fn activate_chain_row(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(&row) = self.chain_rows.get(ix) else {
            return;
        };
        self.chain_cursor = ix;
        match row {
            ChainRow::Chat { chat, .. } => {
                let slot = chat.unwrap_or(self.graph.chats.len());
                self.chain_chats_collapsed[slot] = !self.chain_chats_collapsed[slot];
                self.rebuild_chain_rows();
                if let Some(pos) = self
                    .chain_rows
                    .iter()
                    .position(|r| matches!(*r, ChainRow::Chat { chat: c, .. } if c == chat))
                {
                    self.chain_cursor = pos;
                    self.chain_list.scroll_to_reveal_item(pos);
                }
                cx.notify();
            }
            ChainRow::Chain { chain, .. } => {
                let concl = self.graph.chains[chain].conclusion;
                if self.picking_path {
                    self.set_path_target(concl, cx);
                } else {
                    self.select(Some(concl), true, false, cx);
                }
            }
        }
    }

    pub(super) fn toggle_chain_expanded(&mut self, chain: usize, cx: &mut Context<Self>) {
        if self.chains_detailed {
            self.chains_detailed = false;
            self.expanded_chains.clear();
        } else if !self.expanded_chains.remove(&chain) {
            self.expanded_chains.insert(chain);
        }
        self.rebuild_chain_rows();
        cx.notify();
    }

    pub(super) fn render_chains_view(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = self.theme;
        let insets = self.insets();
        let top = (GAP + TOOLBAR_HEIGHT + 8.0) * self.ui_scale;
        let total_chains = self.chains_total;

        let seg_pill = |id: &'static str, text: SharedString, active: bool| {
            div()
                .id(id)
                .h(u(22.0))
                .px_2()
                .flex()
                .items_center()
                .gap_1p5()
                .rounded(u(5.0))
                .text_size(TEXT_XS)
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if active {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .when(active, |d| d.bg(with_alpha(theme.accent, 0.14)))
                .when(!active, |d| d.hover(|s| s.bg(theme.hover)))
                .cursor_pointer()
                .child(text)
        };

        let scope_switch = self.selected.map(|sel| {
            let around = self.chains_only_selected;
            let name = &self.graph.nodes[sel].name;
            div()
                .p_0p5()
                .flex()
                .items_center()
                .gap_0p5()
                .rounded(u(7.0))
                .bg(theme.field)
                .child(
                    seg_pill("chains-all", SharedString::new_static("All"), !around).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            if this.chains_only_selected {
                                this.chains_only_selected = false;
                                this.rebuild_chain_rows();
                                cx.notify();
                            }
                        }),
                    ),
                )
                .child(
                    seg_pill(
                        "chains-around",
                        SharedString::from(format!("Around {name}")),
                        around,
                    )
                    .max_w(u(200.0))
                    .truncate()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if !this.chains_only_selected {
                            this.chains_only_selected = true;
                            this.rebuild_chain_rows();
                            cx.notify();
                        }
                    })),
                )
        });

        let detail_switch = div()
            .p_0p5()
            .flex()
            .items_center()
            .gap_0p5()
            .rounded(u(7.0))
            .bg(theme.field)
            .child(
                seg_pill(
                    "chains-compact",
                    SharedString::new_static("Compact"),
                    !self.chains_detailed,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.chains_detailed = false;
                    this.expanded_chains.clear();
                    this.rebuild_chain_rows();
                    cx.notify();
                })),
            )
            .child(
                seg_pill(
                    "chains-detailed",
                    SharedString::new_static("Detailed"),
                    self.chains_detailed,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.chains_detailed = true;
                    this.rebuild_chain_rows();
                    cx.notify();
                })),
            );

        let header = div()
            .h(u(44.0))
            .flex_none()
            .px_5()
            .flex()
            .items_center()
            .gap_2p5()
            .border_b_1()
            .border_color(theme.border)
            .child(icon(Icon::ListTree, 15.0, theme.accent))
            .child(label("Chains", &theme))
            .child(badge(format!("{total_chains}"), &theme))
            .child(
                div()
                    .text_size(TEXT_XS)
                    .text_color(theme.text_faint)
                    .child("claim \u{2190} supporting premises"),
            )
            .child(div().flex_1())
            .children(scope_switch)
            .child(detail_switch);

        let body: AnyElement = if self.chain_rows.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_size(TEXT_SM)
                .text_color(theme.text_faint)
                .child("No reasoning chains match the current filter.")
                .into_any_element()
        } else {
            list(
                self.chain_list.clone(),
                cx.processor(|this, ix: usize, _window, cx| this.render_chain_row(ix, cx)),
            )
            .size_full()
            .into_any_element()
        };

        card(&theme)
            .id("chains-view")
            .absolute()
            .top(px(top))
            .bottom(px(insets.bottom + GAP * self.ui_scale))
            .left(px(insets.left))
            .right(px(insets.right))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(header)
            .child(div().flex_1().min_h_0().pb_4().child(body))
    }

    fn render_chain_row(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let fonts = &self.fonts;
        let Some(&row) = self.chain_rows.get(ix) else {
            return div().into_any_element();
        };
        let is_cursor = ix == self.chain_cursor;

        // Center content in a readable measure so prose lines do not stretch across wide screens.
        let wrap = |inner: AnyElement| -> AnyElement {
            div()
                .w_full()
                .flex()
                .justify_center()
                .child(div().w_full().max_w(u(760.0)).px_5().child(inner))
                .into_any_element()
        };

        match row {
            ChainRow::Chat { chat, count } => {
                let slot = chat.unwrap_or(self.graph.chats.len());
                let collapsed = self.chain_chats_collapsed[slot]
                    && !self.searching()
                    && !(self.chains_only_selected && self.selected.is_some());
                let (title, marker) = match chat {
                    Some(c) => {
                        let ch = &self.graph.chats[c];
                        (
                            SharedString::from(ch.display_title().to_string()),
                            theme.region_label(region_hue(&ch.id)),
                        )
                    }
                    None => (SharedString::new_static("Without a chat"), theme.text_faint),
                };
                let count_label = if count == 1 {
                    "1 chain".to_string()
                } else {
                    format!("{count} chains")
                };
                wrap(
                    div()
                        .pt_4()
                        .pb_1()
                        .child(
                            div()
                                .id(("chain-chat", ix))
                                .px_2()
                                .py_1p5()
                                .flex()
                                .items_center()
                                .gap_2()
                                .rounded(u(8.0))
                                .border_b_1()
                                .border_color(with_alpha(theme.border, 0.5))
                                .cursor_pointer()
                                .when(is_cursor, |d| d.bg(theme.active))
                                .when(!is_cursor, |d| d.hover(|s| s.bg(theme.hover)))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.activate_chain_row(ix, cx)
                                }))
                                .child(icon(
                                    if collapsed {
                                        Icon::ChevronRight
                                    } else {
                                        Icon::ChevronDown
                                    },
                                    14.0,
                                    theme.text_faint,
                                ))
                                .child(dot(marker, 8.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(TEXT_BASE)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme.text)
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .text_size(TEXT_XS)
                                        .text_color(theme.text_faint)
                                        .child(count_label),
                                ),
                        )
                        .into_any_element(),
                )
            }
            ChainRow::Chain { chain, expanded } => {
                let c = &self.graph.chains[chain];
                let concl = &self.graph.nodes[c.conclusion];
                let concl_selected = self.selected == Some(c.conclusion);
                let concl_color = if concl_selected {
                    theme.selected
                } else {
                    theme.consequence
                };
                let arg_badge = (concl.concluded_by.len() > 1).then(|| {
                    let pos = concl
                        .concluded_by
                        .iter()
                        .position(|&ci| ci == chain)
                        .map_or(1, |i| i + 1);
                    format!("{pos}/{}", concl.concluded_by.len())
                });

                let actions = div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_0p5()
                    .invisible()
                    .group_hover("chain-row", |s| s.visible())
                    .child(
                        icon_button(("chain-copy", chain), Icon::Copy, true, false, &theme)
                            .size(u(22.0))
                            .tooltip(tooltip("Copy chain", None, &theme, fonts))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.copy_chain(chain, cx);
                            })),
                    )
                    .child(
                        icon_button(("chain-locate", chain), Icon::Locate, true, false, &theme)
                            .size(u(22.0))
                            .tooltip(tooltip("Show on canvas", None, &theme, fonts))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                let concl = this.graph.chains[chain].conclusion;
                                this.view_mode = ViewMode::Canvas;
                                this.save_state();
                                this.select(Some(concl), true, true, cx);
                            })),
                    );

                let match_style = HighlightStyle {
                    color: Some(theme.matched),
                    font_weight: Some(FontWeight::BOLD),
                    ..Default::default()
                };
                let has_hits = !self.hit_by_node.is_empty();
                let highlight_name = |node_ix: usize, text: &str| -> AnyElement {
                    let ranges = has_hits
                        .then(|| self.hit_by_node.get(&node_ix))
                        .flatten()
                        .map(|&hi| &self.hits[hi].name_ranges)
                        .filter(|r| !r.is_empty());
                    match ranges {
                        Some(r) => StyledText::new(SharedString::from(text.to_string()))
                            .with_highlights(r.iter().cloned().map(|range| (range, match_style)))
                            .into_any_element(),
                        None => SharedString::from(text.to_string()).into_any_element(),
                    }
                };
                let highlight_stmt = |node_ix: usize, text: &str| -> AnyElement {
                    let ranges = has_hits
                        .then(|| self.hit_by_node.get(&node_ix))
                        .flatten()
                        .map(|&hi| &self.hits[hi].statement_ranges)
                        .filter(|r| !r.is_empty());
                    match ranges {
                        Some(r) => StyledText::new(SharedString::from(text.to_string()))
                            .with_highlights(r.iter().cloned().map(|range| (range, match_style)))
                            .into_any_element(),
                        None => ui::prose(text, &theme),
                    }
                };

                let mut premises = div()
                    .ml(u(34.0))
                    .mt_1()
                    .pl_3()
                    .border_l_2()
                    .border_color(with_alpha(theme.premise, 0.45))
                    .flex()
                    .flex_col()
                    .gap_1();

                for (pi, &p) in c.premises.iter().enumerate() {
                    let pn = &self.graph.nodes[p];
                    let p_sel = self.selected == Some(p);
                    let upstream = pn.concluded_by.len();
                    let upstream_names: Option<String> = (expanded && upstream > 0).then(|| {
                        let first = &self.graph.chains[pn.concluded_by[0]];
                        let names: Vec<&str> = first
                            .premises
                            .iter()
                            .map(|&u| self.graph.nodes[u].name.as_str())
                            .collect();
                        if upstream > 1 {
                            format!("from {} (+{} more)", names.join(", "), upstream - 1)
                        } else {
                            format!("from {}", names.join(", "))
                        }
                    });
                    premises = premises.child(
                        div()
                            .id(("chain-prem", chain * 64 + pi))
                            .px_1p5()
                            .py_0p5()
                            .rounded(u(5.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme.hover))
                            .tooltip(tooltip(pn.statement.clone(), None, &theme, fonts))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                if this.picking_path {
                                    this.set_path_target(p, cx);
                                } else {
                                    this.select(Some(p), true, false, cx);
                                }
                            }))
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(dot(
                                        if p_sel { theme.selected } else { theme.premise },
                                        6.0,
                                    ))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(TEXT_SM)
                                            .font_weight(if p_sel {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(if p_sel {
                                                theme.selected
                                            } else {
                                                theme.text
                                            })
                                            .child(highlight_name(p, &pn.name)),
                                    )
                                    .when(!expanded && upstream > 0, |d| {
                                        d.child(
                                            div()
                                                .flex_none()
                                                .text_size(TEXT_XS)
                                                .text_color(theme.text_faint)
                                                .child(format!("\u{2190} {upstream}")),
                                        )
                                    }),
                            )
                            .when(expanded && !pn.statement.is_empty(), |d| {
                                d.child(
                                    div()
                                        .pl(u(14.0))
                                        .font_family(fonts.prose.clone())
                                        .text_size(TEXT_XS)
                                        .line_height(u(17.0))
                                        .text_color(theme.text_muted)
                                        .child(highlight_stmt(p, &pn.statement)),
                                )
                            })
                            .when_some(upstream_names, |d, from| {
                                d.child(
                                    div()
                                        .pl(u(14.0))
                                        .text_size(TEXT_XS)
                                        .text_color(theme.text_faint)
                                        .child(from),
                                )
                            }),
                    );
                }

                let accent_bar = if is_cursor {
                    theme.accent
                } else if concl_selected {
                    theme.selected
                } else {
                    with_alpha(theme.border, 0.0)
                };

                let entry = div()
                    .id(("chain-row", ix))
                    .group("chain-row")
                    .w_full()
                    .py_2p5()
                    .pl_2()
                    .pr_2p5()
                    .border_b_1()
                    .border_color(with_alpha(theme.border, 0.35))
                    .rounded(u(8.0))
                    .when(is_cursor, |d| d.bg(with_alpha(theme.active, 0.7)))
                    .when(!is_cursor && concl_selected, |d| {
                        d.bg(with_alpha(theme.selected, 0.06))
                    })
                    .when(!is_cursor, |d| {
                        d.hover(|s| s.bg(with_alpha(theme.hover, 0.55)))
                    })
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener({
                            let concl_ix = c.conclusion;
                            move |this, e: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.open_context_menu(
                                    e.position,
                                    ContextMenuTarget::Node(concl_ix),
                                    cx,
                                );
                            }
                        }),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.activate_chain_row(ix, cx)
                    }))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_none()
                                    .w(u(2.0))
                                    .h(u(16.0))
                                    .rounded_full()
                                    .bg(accent_bar),
                            )
                            .child(
                                div()
                                    .id(("chain-exp", chain))
                                    .size(u(18.0))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(u(4.0))
                                    .hover(|s| s.bg(theme.hover))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        cx.stop_propagation();
                                        this.toggle_chain_expanded(chain, cx);
                                    }))
                                    .child(icon(
                                        if expanded {
                                            Icon::ChevronDown
                                        } else {
                                            Icon::ChevronRight
                                        },
                                        12.0,
                                        theme.text_faint,
                                    )),
                            )
                            .child(dot(concl_color, 7.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(TEXT_BASE)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text)
                                    .child(highlight_name(c.conclusion, &concl.name)),
                            )
                            .when_some(arg_badge, |d, b| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .text_size(TEXT_XS)
                                        .text_color(theme.text_faint)
                                        .child(b),
                                )
                            })
                            .child(actions),
                    )
                    .when(!concl.statement.is_empty(), |d| {
                        d.child(
                            div()
                                .pl(u(34.0))
                                .font_family(fonts.prose.clone())
                                .text_size(TEXT_SM)
                                .line_height(u(19.0))
                                .text_color(theme.text_muted)
                                .child(highlight_stmt(c.conclusion, &concl.statement)),
                        )
                    })
                    .child(premises);

                wrap(entry.into_any_element())
            }
        }
    }
}
