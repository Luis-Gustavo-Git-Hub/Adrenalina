use super::{
    detachable_page::{DetachablePage, DetachablePageInit, DetachablePageMsg},
    pages::PageId,
    utils::ext::RelmLaunchable,
};
use crate::I18N;
use adw::prelude::*;
use i18n_embed_fl::fl;
use relm4::{ComponentController, ComponentParts, ComponentSender, binding::BoolBinding};
use std::cell::{Cell, RefCell};

thread_local! {
    static GAME_APPLY_BUTTON: RefCell<Option<gtk::Button>> = const { RefCell::new(None) };
    static GAME_DETAILS_OPEN: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn module_icon(bytes: &'static [u8]) -> gtk::Image {
    let texture = if bytes.starts_with(b"<svg") {
        let loader =
            gdk_pixbuf::PixbufLoader::with_type("svg").expect("SVG loader should be available");
        loader.write(bytes).expect("module icon should be loadable");
        loader.close().expect("module icon should be complete");
        gtk::gdk::Texture::for_pixbuf(&loader.pixbuf().expect("module icon should decode"))
    } else {
        gtk::gdk::Texture::from_bytes(&gtk::glib::Bytes::from_static(bytes))
            .expect("generated module icon should be loadable")
    };
    let image = gtk::Image::from_paintable(Some(&texture));
    image.set_pixel_size(21);
    image.add_css_class("ember-module-icon");
    image
}

pub fn set_game_details_open(open: bool, sensitive: bool) {
    GAME_DETAILS_OPEN.with(|state| state.set(open));
    GAME_APPLY_BUTTON.with(|button| {
        if let Some(button) = button.borrow().as_ref() {
            button.set_visible(open);
            button.set_sensitive(sensitive);
        }
    });
}

pub fn set_game_apply_sensitive(sensitive: bool) {
    GAME_APPLY_BUTTON.with(|button| {
        if let Some(button) = button.borrow().as_ref() {
            button.set_sensitive(sensitive);
        }
    });
}

pub struct PageNavigation {
    pages: Vec<relm4::Controller<DetachablePage>>,
    primary_tabs: Vec<gtk::ToggleButton>,
    secondary_tabs: Vec<(usize, gtk::ToggleButton)>,
    secondary_bar: gtk::Box,
    game_apply_button: gtk::Button,
}

impl PageNavigation {
    pub fn append_secondary_widget(&self, widget: &gtk::Widget) {
        self.secondary_bar.append(widget);
    }
}

pub struct PageNavigationInit {
    pub pages: Vec<(PageId, String, gtk::Widget)>,
    pub parent: adw::ApplicationWindow,
    pub sensitive: BoolBinding,
}

#[derive(Debug)]
pub enum PageNavigationMsg {
    Select(usize),
    SelectGroup(usize),
    SyncSelection,
    CloseWindows,
}

fn group(id: PageId) -> usize {
    match id {
        PageId::Home => 0,
        PageId::Gaming => 1,
        PageId::Capture => 2,
        PageId::Oc | PageId::Metrics => 3,
        PageId::Info | PageId::Software | PageId::Displays => 4,
        PageId::Crash => 5,
    }
}

#[relm4::component(pub)]
impl relm4::Component for PageNavigation {
    type Init = PageNavigationInit;
    type Input = PageNavigationMsg;
    type Output = ();
    type CommandOutput = ();

    view! {
        #[root]
        gtk::Box {
            set_orientation: gtk::Orientation::Vertical,
            add_css_class: "ember-navigation",

            #[name = "primary_bar"]
            gtk::Box {
                add_css_class: "ember-tabs",
                set_orientation: gtk::Orientation::Horizontal,
            },

            #[name = "secondary_bar"]
            gtk::Box {
                add_css_class: "ember-subtabs",
                set_orientation: gtk::Orientation::Horizontal,
            },
        },

        #[name = "stack"]
        gtk::Stack {
            set_vhomogeneous: false,
            connect_visible_child_name_notify => PageNavigationMsg::SyncSelection,
        },
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let pages: Vec<_> = init
            .pages
            .into_iter()
            .map(|(id, title, content)| {
                DetachablePage::detach(DetachablePageInit {
                    id,
                    title,
                    content,
                    parent: init.parent.clone(),
                    sensitive: if id == PageId::Capture {
                        BoolBinding::new(true)
                    } else {
                        init.sensitive.clone()
                    },
                })
            })
            .collect();
        let widgets = view_output!();
        let mut primary_tabs = Vec::new();
        for (index, label, icon) in [
            (
                0,
                fl!(I18N, "nav-home"),
                include_bytes!("../../assets/module-icons/home.png").as_slice(),
            ),
            (
                1,
                fl!(I18N, "nav-gaming"),
                include_bytes!("../../assets/module-icons/gaming.png").as_slice(),
            ),
            (
                2,
                fl!(I18N, "nav-capture"),
                include_bytes!("../../assets/module-icons/capture.svg").as_slice(),
            ),
            (
                3,
                fl!(I18N, "nav-performance"),
                include_bytes!("../../assets/module-icons/performance.png").as_slice(),
            ),
            (
                4,
                fl!(I18N, "nav-system"),
                include_bytes!("../../assets/module-icons/system.png").as_slice(),
            ),
        ] {
            let tab = gtk::ToggleButton::new();
            tab.add_css_class("ember-primary-tab");
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            content.append(&module_icon(icon));
            content.append(&gtk::Label::new(Some(&label)));
            tab.set_child(Some(&content));
            let tab_sender = sender.clone();
            tab.connect_clicked(move |_| tab_sender.input(PageNavigationMsg::SelectGroup(index)));
            widgets.primary_bar.append(&tab);
            primary_tabs.push(tab);
        }
        let tab_spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        tab_spacer.set_hexpand(true);
        widgets.primary_bar.append(&tab_spacer);
        let game_apply_button = gtk::Button::with_label(&fl!(I18N, "apply-changes"));
        game_apply_button.add_css_class("ember-game-apply-button");
        game_apply_button.add_css_class("suggested-action");
        game_apply_button.set_visible(false);
        game_apply_button.connect_clicked(|_| {
            super::game_details::apply_game_preferences_if_open();
        });
        widgets.primary_bar.append(&game_apply_button);
        GAME_APPLY_BUTTON.with(|button| {
            *button.borrow_mut() = Some(game_apply_button.clone());
        });

        let mut secondary_tabs = Vec::new();
        for (index, page) in pages.iter().enumerate() {
            let id = page.model().init.id;
            widgets
                .stack
                .add_titled(page.widget(), Some(id.as_str()), &page.model().init.title);
            if matches!(id, PageId::Home | PageId::Gaming | PageId::Capture) {
                continue;
            }
            let tab = gtk::ToggleButton::with_label(&page.model().init.title);
            tab.add_css_class("ember-secondary-tab");
            let tab_sender = sender.clone();
            tab.connect_clicked(move |_| tab_sender.input(PageNavigationMsg::Select(index)));
            widgets.secondary_bar.append(&tab);
            secondary_tabs.push((index, tab));
        }
        let model = Self {
            pages,
            primary_tabs,
            secondary_tabs,
            secondary_bar: widgets.secondary_bar.clone(),
            game_apply_button,
        };
        root.set_hexpand(true);
        ComponentParts { model, widgets }
    }

    fn update_with_view(
        &mut self,
        widgets: &mut Self::Widgets,
        msg: Self::Input,
        sender: ComponentSender<Self>,
        _root: &Self::Root,
    ) {
        match msg {
            PageNavigationMsg::Select(index) => {
                if let Some(page) = self.pages.get(index) {
                    widgets
                        .stack
                        .set_visible_child_name(page.model().init.id.as_str());
                }
                sender.input(PageNavigationMsg::SyncSelection);
            }
            PageNavigationMsg::SelectGroup(target) => {
                if let Some(page) = self
                    .pages
                    .iter()
                    .find(|page| group(page.model().init.id) == target)
                {
                    widgets
                        .stack
                        .set_visible_child_name(page.model().init.id.as_str());
                }
                sender.input(PageNavigationMsg::SyncSelection);
            }
            PageNavigationMsg::SyncSelection => {
                let selected = self.pages.iter().position(|page| {
                    Some(page.model().init.id.as_str())
                        == widgets.stack.visible_child_name().as_deref()
                });
                let active_group = selected.map(|index| group(self.pages[index].model().init.id));
                for (index, tab) in self.primary_tabs.iter().enumerate() {
                    tab.set_active(active_group == Some(index));
                }
                for (index, tab) in &self.secondary_tabs {
                    let visible = active_group == Some(group(self.pages[*index].model().init.id));
                    tab.set_visible(visible);
                    tab.set_active(selected == Some(*index));
                }
                self.secondary_bar
                    .set_visible(matches!(active_group, Some(3 | 4)));
                self.game_apply_button
                    .set_visible(active_group == Some(1) && GAME_DETAILS_OPEN.with(Cell::get));
            }
            PageNavigationMsg::CloseWindows => {
                for page in &self.pages {
                    page.emit(DetachablePageMsg::Attach);
                }
            }
        }
    }
}
