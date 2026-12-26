// Get Mods: every mod but the core ones, each with a button that adds it.
impl Launcher {
    /// Picks which Get Mods entries are listed, also for the next time the app starts.
    fn show_offers(&mut self, filter: StoreFilter, cx: &mut Context<Self>) {
        self.store_filter = filter;
        let mut controller = self.controller.lock().unwrap();
        if let Err(error) = controller.set_store_filter(filter) {
            controller.note("WARN", format!("[launcher] Could not save the Get Mods filter: {error:#}"));
        }
        cx.notify();
    }
    fn store_page(&self, f: Frame, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        const GAP: f32 = 14.;
        // The cards end a little before the edge of the page.
        const END: f32 = 8.;
        let running = self.state.engine.is_some();
        let shown = self.offers_shown();
        let count = format!("{} of {}", shown.len(), self.state.offers.len());
        let body = if shown.is_empty() {
            let all = slate::button("clear-store-search", Kind::Outline, true).child("Show all mods").on_click(cx.listener(
                |view, _, _, cx| {
                    view.filter_text.clear();
                    view.filter.update(cx, |input, cx| input.set_text(String::new(), cx));
                    view.show_offers(StoreFilter::All, cx);
                },
            ));
            slate::nothing("No mods match.", Some(all.into_any_element()))
        } else {
            let columns = if (f.page - END - GAP) / 2. < 360. { 1 } else { 2 };
            let mut grid = div().w_full().pr(px(END)).flex().flex_col().gap(px(GAP));
            for line in shown.chunks(columns) {
                let ids = line.iter().map(|&at| self.state.offers[at].id.as_str()).collect::<Vec<_>>().join("\n");
                let (view, line) = (cx.entity(), line.to_vec());
                grid = grid.child(self.mod_rows.row(Some(format!("get {columns}\n{ids}").into()), move |cx| {
                    view.update(cx, |view, cx| {
                        let mut row = div().w_full().flex().gap(px(GAP));
                        for col in 0..columns {
                            let offer = line.get(col).and_then(|&at| view.state.offers.get(at));
                            row = row.child(
                                div().flex_1().min_w_0().children(offer.map(|offer| view.offer_card(offer, running, cx))),
                            );
                        }
                        row.into_any_element()
                    })
                }));
            }
            grid
        };
        // The files of a pack that several mods share are downloaded once.
        let mut packs: Vec<u64> = self.state.offers.iter().map(|offer| offer.download).filter(|size| *size > 0).collect();
        packs.sort_unstable();
        packs.dedup();
        let total: u64 = packs.iter().sum();
        let all = if total == 0 { "Install all".to_owned() } else { format!("Install all ({})", store::megabytes(total)) };
        let complete = self.state.offers.iter().all(|offer| offer.installed);
        let message = match self.mod_download() {
            Some((title, transfer)) => download_line(title, transfer, f.compact),
            None => div().flex().items_center().text_size(px(13.)).text_color(rgb(slate::muted())).child(
                div().min_w_0().truncate().child(if complete {
                    "You have every mod."
                } else {
                    "Pick the mods you want. They are switched on right away."
                }),
            ),
        };
        let filter = |id: &'static str, text: &'static str, filter: StoreFilter| {
            slate::segment(id, self.store_filter == filter)
                .child(text)
                .on_click(cx.listener(move |view, _, _, cx| view.show_offers(filter, cx)))
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(slate::heading("Get Mods", Some(count)).when(
                !complete && self.store_filter != StoreFilter::Installed,
                |d| {
                    d.child(
                        slate::button("get-all-mods", Kind::Primary, !running)
                            .child(slate::icon("download", slate::on_primary(), 18.))
                            .child(all)
                            .tooltip(crate::meter_tooltip::text(
                                "Installs every mod you don't have yet, also ones hidden by the search.",
                            ))
                            .on_click(cx.listener(|view, _, _, cx| view.get_mods(view.not_installed(), cx))),
                    )
                },
            ))
            .child(
                div()
                    .h(px(42.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(14.))
                    .child(slate::search(&self.filter, true, window, cx).flex_1().max_w(px(365.)))
                    .child(
                        slate::segments()
                            .child(filter("store-filter-all", "All", StoreFilter::All))
                            .child(filter("store-filter-installed", "Installed", StoreFilter::Installed))
                            .child(filter("store-filter-not-installed", "Not installed", StoreFilter::NotInstalled)),
                    ),
            )
            // As high with a download as without, so that the cards stay where they are.
            .child(message.h(px(28.)).mt(px(10.)).mb(px(12.)).flex_shrink_0())
            .when(running, |d| d.child(slate::notice("lock", "Stop Toolbox to add mods.").mb(px(GAP))))
            .child(div().id("get-mods-scroll").flex_1().min_h_0().overflow_y_scroll().child(body))
            .into_any_element()
    }
    fn offer_card(&self, offer: &toolbox_native::mod_store::Offer, running: bool, cx: &mut Context<Self>) -> AnyElement {
        use store::Progress;
        let progress = self.store.of(&offer.id);
        // An installed one can be getting an update.
        let installed = offer.installed && !matches!(progress, Progress::Waiting | Progress::Downloading(_));
        let (about, ink) = match &progress {
            Progress::Failed(error) if !installed => (error.clone(), slate::bad()),
            _ => (offer.about.clone(), slate::muted()),
        };
        let (well, icon_ink) = if installed { (slate::well(), slate::ink()) } else { (slate::offer_well(), slate::offer_ink()) };
        let action = if installed {
            let name = format!("installed-{}", offer.id);
            div()
                .debug_selector(move || name)
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(5.))
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(slate::installed()))
                .child(slate::icon("check", slate::installed(), 16.))
                .child("Installed")
                .into_any_element()
        } else {
            self.get_button(&offer.id, "Install", offer.download, running, cx)
        };
        div()
            .relative()
            .w_full()
            .h(px(120.))
            .px(px(19.))
            .py(px(17.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .rounded(px(17.))
            .border_1()
            .border_color(rgb(slate::raised_edge()))
            .bg(rgb(slate::raised()))
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        div()
                            .size(px(42.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(rgb(well))
                            .child(slate::icon(slate::mod_icon(&offer.id), icon_ink, 21.)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(17.))
                            .line_height(px(24.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(offer.name.clone()),
                    )
                    .child(action),
            )
            .child(
                div()
                    .id(SharedString::from(format!("about-{}", offer.id)))
                    .text_size(px(13.))
                    .line_height(px(17.))
                    .flex_shrink_0()
                    .line_clamp(2)
                    .text_ellipsis()
                    .text_color(rgb(ink))
                    .tooltip(crate::meter_tooltip::text(about.clone()))
                    .child(about),
            )
            .when_some(if let Progress::Downloading(transfer) = progress { Some(transfer) } else { None }, |d, transfer| {
                d.child(div().absolute().left(px(17.)).right(px(17.)).bottom_0().child(slate::bar(transfer.part(), 4.)))
            })
            .into_any_element()
    }
}
