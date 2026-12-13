//! Side-by-side comparison view for pinned propositions.

use std::collections::{HashMap, HashSet};

use gpui::prelude::*;
use gpui::{ClickEvent, Context, Div, SharedString, Stateful, div, px};

use super::{TOOLBAR_HEIGHT, Viewer};
use crate::assets::Icon;
use crate::state::ViewMode;
use crate::theme::{region_hue, with_alpha};
use crate::ui::{
    self, GAP, TEXT_BASE, TEXT_SM, TEXT_XL, TEXT_XS, badge, card, dot, icon, icon_button, kbd,
    label, tooltip, u,
};

impl Viewer {
    pub(super) fn render_compare_view(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = self.theme;
        let fonts = &self.fonts;
        let insets = self.insets();
        let top = (GAP + TOOLBAR_HEIGHT + 8.0) * self.ui_scale;
        let graph = &self.graph;

        let header = div()
            .h(u(44.0))
            .flex_none()
            .px_5()
            .flex()
            .items_center()
            .gap_2p5()
            .border_b_1()
            .border_color(theme.border)
            .child(icon(Icon::Pin, 15.0, theme.accent))
            .child(label("Compare Pinned", &theme))
            .child(badge(format!("{}", self.pins.len()), &theme))
            .child(div().flex_1())
            .when(!self.pins.is_empty(), |d| {
                d.child(
                    div()
                        .id("compare-copy-all")
                        .h(u(26.0))
                        .px_2p5()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .rounded(u(6.0))
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.field)
                        .text_size(TEXT_XS)
                        .text_color(theme.text_muted)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.hover))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.copy_all_pins(cx)))
                        .child(icon(Icon::Copy, 12.0, theme.text_muted))
                        .child("Copy all"),
                )
                .child(
                    div()
                        .id("compare-clear-pins")
                        .h(u(26.0))
                        .px_2p5()
                        .flex()
                        .items_center()
                        .gap_1()
                        .rounded(u(6.0))
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.field)
                        .text_size(TEXT_XS)
                        .text_color(theme.text_faint)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.hover))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.clear_pins(cx);
                        }))
                        .child("Clear pins"),
                )
            });

        let mut container = card(&theme)
            .id("compare-view")
            .absolute()
            .top(px(top))
            .bottom(px(insets.bottom + GAP * self.ui_scale))
            .left(px(insets.left))
            .right(px(insets.right))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(header);

        if self.pins.is_empty() {
            let pin_selected = self.selected.map(|sel| {
                let name = graph.nodes[sel].name.clone();
                div()
                    .id("compare-pin-current")
                    .mt_2()
                    .h(u(30.0))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded(u(8.0))
                    .border_1()
                    .border_color(theme.accent)
                    .bg(with_alpha(theme.accent, 0.14))
                    .text_size(TEXT_SM)
                    .text_color(theme.accent)
                    .cursor_pointer()
                    .hover(|s| s.bg(with_alpha(theme.accent, 0.22)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_pin(cx)))
                    .child(icon(Icon::Pin, 13.0, theme.accent))
                    .child(format!("Pin {name}"))
            });
            return container.child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .px_6()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_size(TEXT_SM)
                            .text_color(theme.text_muted)
                            .child("Press")
                            .child(kbd("ctrl-d", &theme, fonts))
                            .child("on propositions to pin and compare them side by side."),
                    )
                    .children(pin_selected),
            );
        }

        // Compute deduplicated premises/consequences per pin once, along with
        // shared nodes across >= 2 pins and direct pin-to-pin chains.
        let mut prem_counts: HashMap<usize, usize> = HashMap::new();
        let mut cons_counts: HashMap<usize, usize> = HashMap::new();
        let mut direct_links: Vec<(usize, usize)> = Vec::new();
        let mut pin_links: Vec<(Vec<usize>, Vec<usize>)> = Vec::with_capacity(self.pins.len());
        for &pin in &self.pins {
            let n = &graph.nodes[pin];
            let mut prems: Vec<usize> = Vec::new();
            for &c in &n.concluded_by {
                for &p in &graph.chains[c].premises {
                    if !prems.contains(&p) {
                        prems.push(p);
                        *prem_counts.entry(p).or_default() += 1;
                    }
                }
            }
            let mut cons: Vec<usize> = Vec::new();
            for &c in &n.premise_of {
                let target = graph.chains[c].conclusion;
                if !cons.contains(&target) {
                    cons.push(target);
                    *cons_counts.entry(target).or_default() += 1;
                    if target != pin && self.pins.contains(&target) {
                        direct_links.push((pin, target));
                    }
                }
            }
            pin_links.push((prems, cons));
        }
        let shared_premises: HashSet<usize> = prem_counts
            .into_iter()
            .filter(|&(_, count)| count >= 2)
            .map(|(n, _)| n)
            .collect();
        let shared_consequences: HashSet<usize> = cons_counts
            .into_iter()
            .filter(|&(_, count)| count >= 2)
            .map(|(n, _)| n)
            .collect();

        if self.pins.len() >= 2
            && (!direct_links.is_empty()
                || !shared_premises.is_empty()
                || !shared_consequences.is_empty())
        {
            let mut strip = div()
                .flex_none()
                .px_5()
                .py_2()
                .border_b_1()
                .border_color(with_alpha(theme.border, 0.7))
                .bg(with_alpha(theme.field, 0.55))
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2();

            for (i, &(a, b)) in direct_links.iter().enumerate() {
                strip = strip.child(
                    div()
                        .id(("cmp-link", i))
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .border_1()
                        .border_color(with_alpha(theme.accent, 0.5))
                        .bg(with_alpha(theme.accent, 0.12))
                        .text_size(TEXT_XS)
                        .text_color(theme.text)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.hover))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.select(Some(a), true, false, cx);
                            this.set_path_target(b, cx);
                        }))
                        .child(format!(
                            "{} \u{2192} {}",
                            graph.nodes[a].name, graph.nodes[b].name
                        )),
                );
            }

            let mut shared_p: Vec<usize> = shared_premises.iter().copied().collect();
            shared_p.sort_unstable();
            if !shared_p.is_empty() {
                strip = strip.child(
                    div()
                        .text_size(TEXT_XS)
                        .text_color(theme.text_faint)
                        .child("Shared premises:"),
                );
                for n in shared_p {
                    let name = SharedString::from(graph.nodes[n].name.clone());
                    let stmt = graph.nodes[n].statement.clone();
                    strip = strip.child(
                        div()
                            .id(("cmp-sp", n))
                            .px_2()
                            .py_0p5()
                            .flex()
                            .items_center()
                            .gap_1()
                            .rounded_full()
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.card)
                            .text_size(TEXT_XS)
                            .text_color(theme.text)
                            .cursor_pointer()
                            .hover(|s| s.bg(theme.hover))
                            .tooltip(tooltip(stmt, None, &theme, fonts))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.select(Some(n), true, false, cx);
                            }))
                            .child(dot(theme.premise, 6.0))
                            .child(name),
                    );
                }
            }

            let mut shared_c: Vec<usize> = shared_consequences.iter().copied().collect();
            shared_c.sort_unstable();
            if !shared_c.is_empty() {
                strip = strip.child(
                    div()
                        .text_size(TEXT_XS)
                        .text_color(theme.text_faint)
                        .child("Shared consequences:"),
                );
                for n in shared_c {
                    let name = SharedString::from(graph.nodes[n].name.clone());
                    let stmt = graph.nodes[n].statement.clone();
                    strip = strip.child(
                        div()
                            .id(("cmp-sc", n))
                            .px_2()
                            .py_0p5()
                            .flex()
                            .items_center()
                            .gap_1()
                            .rounded_full()
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.card)
                            .text_size(TEXT_XS)
                            .text_color(theme.text)
                            .cursor_pointer()
                            .hover(|s| s.bg(theme.hover))
                            .tooltip(tooltip(stmt, None, &theme, fonts))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.select(Some(n), true, false, cx);
                            }))
                            .child(dot(theme.consequence, 6.0))
                            .child(name),
                    );
                }
            }

            container = container.child(strip);
        }

        const PIN_KEYS: [&str; 9] = [
            "ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4", "ctrl-5", "ctrl-6", "ctrl-7", "ctrl-8",
            "ctrl-9",
        ];

        let mut columns = div()
            .id("compare-columns")
            .flex_1()
            .min_h_0()
            .p_4()
            .flex()
            .gap_3()
            .overflow_x_scroll();

        for (i, (&pin, (prems, cons))) in self.pins.iter().zip(pin_links).enumerate() {
            let n = &graph.nodes[pin];
            let is_sel = self.selected == Some(pin);
            let chat = n.chats.first().map(|&c| &graph.chats[c]);

            let col_header = div()
                .flex_none()
                .px_3()
                .py_2()
                .border_b_1()
                .border_color(with_alpha(theme.border, 0.6))
                .flex()
                .items_center()
                .gap_1p5()
                .when_some(PIN_KEYS.get(i).copied(), |d, key| {
                    d.child(kbd(key, &theme, fonts))
                })
                .when_some(chat, |d, ch| {
                    d.child(dot(theme.region_label(region_hue(&ch.id)), 7.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(TEXT_XS)
                                .text_color(theme.text_faint)
                                .child(SharedString::from(ch.display_title().to_string())),
                        )
                })
                .when(chat.is_none(), |d| d.child(div().flex_1()))
                .child(
                    icon_button(("cmp-loc", pin), Icon::Locate, true, false, &theme)
                        .size(u(22.0))
                        .tooltip(tooltip("Show on canvas", None, &theme, fonts))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.view_mode = ViewMode::Canvas;
                            this.save_state();
                            this.select(Some(pin), true, true, cx);
                        })),
                )
                .child(
                    icon_button(("cmp-copy", pin), Icon::Copy, true, false, &theme)
                        .size(u(22.0))
                        .tooltip(tooltip("Copy proposition", None, &theme, fonts))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.copy_node(pin, cx);
                        })),
                )
                .child(
                    icon_button(("cmp-unpin", pin), Icon::X, true, false, &theme)
                        .size(u(22.0))
                        .tooltip(tooltip("Unpin", None, &theme, fonts))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.unpin_node(pin, cx);
                        })),
                );

            let mut col_body = div()
                .id(("cmp-col-body", pin))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p_4()
                .flex()
                .flex_col()
                .gap_3p5()
                .child(
                    div()
                        .id(("cmp-title", pin))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.select(Some(pin), true, false, cx);
                        }))
                        .child(ui::title(n.name.clone(), TEXT_XL, &theme, fonts)),
                )
                .child(
                    div()
                        .font_family(fonts.prose.clone())
                        .text_size(TEXT_BASE)
                        .line_height(u(21.0))
                        .text_color(theme.text_muted)
                        .child(ui::prose(&n.statement, &theme)),
                );

            if !n.aliases.is_empty() {
                let mut aliases = div().flex().flex_col().gap_1();
                for alias in n.aliases.iter().take(3) {
                    aliases = aliases.child(
                        div()
                            .pl_2p5()
                            .border_l_2()
                            .border_color(theme.border)
                            .font_family(fonts.prose.clone())
                            .text_size(TEXT_XS)
                            .text_color(theme.text_faint)
                            .child(ui::prose(alias, &theme)),
                    );
                }
                col_body = col_body.child(aliases);
            }

            if !prems.is_empty() {
                let mut list = div()
                    .pl_2p5()
                    .border_l_2()
                    .border_color(with_alpha(theme.premise, 0.45))
                    .flex()
                    .flex_col()
                    .gap_1p5();
                for (pi, p) in prems.into_iter().enumerate() {
                    let pn = &graph.nodes[p];
                    let is_shared = shared_premises.contains(&p);
                    list = list.child(
                        div()
                            .id(("cmp-p", pin * 128 + pi))
                            .px_1p5()
                            .py_0p5()
                            .rounded(u(5.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme.hover))
                            .tooltip(tooltip(pn.statement.clone(), None, &theme, fonts))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.select(Some(p), true, false, cx);
                            }))
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(dot(theme.premise, 6.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(TEXT_SM)
                                            .text_color(theme.text)
                                            .child(SharedString::from(pn.name.clone())),
                                    )
                                    .when(is_shared, |d| {
                                        d.child(
                                            div()
                                                .flex_none()
                                                .px_1()
                                                .rounded(u(4.0))
                                                .bg(with_alpha(theme.accent, 0.14))
                                                .text_size(TEXT_XS)
                                                .text_color(theme.accent)
                                                .child("shared"),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .pl(u(13.0))
                                    .truncate()
                                    .font_family(fonts.prose.clone())
                                    .text_size(TEXT_XS)
                                    .text_color(theme.text_faint)
                                    .child(SharedString::from(pn.statement.clone())),
                            ),
                    );
                }
                col_body = col_body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(label("Follows from", &theme))
                        .child(list),
                );
            }

            if !cons.is_empty() {
                let mut list = div()
                    .pl_2p5()
                    .border_l_2()
                    .border_color(with_alpha(theme.consequence, 0.45))
                    .flex()
                    .flex_col()
                    .gap_1p5();
                for (ci, c) in cons.into_iter().enumerate() {
                    let cn = &graph.nodes[c];
                    let is_shared = shared_consequences.contains(&c);
                    list = list.child(
                        div()
                            .id(("cmp-c", pin * 128 + ci))
                            .px_1p5()
                            .py_0p5()
                            .rounded(u(5.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme.hover))
                            .tooltip(tooltip(cn.statement.clone(), None, &theme, fonts))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.select(Some(c), true, false, cx);
                            }))
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(dot(theme.consequence, 6.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(TEXT_SM)
                                            .text_color(theme.text)
                                            .child(SharedString::from(cn.name.clone())),
                                    )
                                    .when(is_shared, |d| {
                                        d.child(
                                            div()
                                                .flex_none()
                                                .px_1()
                                                .rounded(u(4.0))
                                                .bg(with_alpha(theme.accent, 0.14))
                                                .text_size(TEXT_XS)
                                                .text_color(theme.accent)
                                                .child("shared"),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .pl(u(13.0))
                                    .truncate()
                                    .font_family(fonts.prose.clone())
                                    .text_size(TEXT_XS)
                                    .text_color(theme.text_faint)
                                    .child(SharedString::from(cn.statement.clone())),
                            ),
                    );
                }
                col_body = col_body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(label("Leads to", &theme))
                        .child(list),
                );
            }

            columns = columns.child(
                div()
                    .flex_1()
                    .min_w(u(290.0))
                    .h_full()
                    .rounded(u(10.0))
                    .border_1()
                    .border_color(if is_sel { theme.selected } else { theme.border })
                    .bg(with_alpha(theme.field, 0.5))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(col_header)
                    .child(col_body),
            );
        }

        container.child(columns)
    }
}
