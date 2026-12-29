use super::*;
use super::super::{panel::Section, setup::policy_url};
#[cfg(fc_publish_dev)]
use super::super::setup::developer;

pub(super) fn unconfigured(ui: &mut Ui, p: &Pal, s: &mut Section) {
    #[cfg(fc_publish_dev)]
    developer_setup(ui, p, s);
    #[cfg(not(fc_publish_dev))]
    w::wrap(ui, p, crate::tf!("Подключение {} пока недоступно в этой сборке.", s.site.name()), w::T_TEXT, false);
    w::line(ui, p);
    fields::edit(ui, p, &mut s.template, true);
}

#[cfg(fc_publish_dev)]
fn developer_setup(ui: &mut Ui, p: &Pal, s: &mut Section) {
    let google = s.site == Platform::YouTube;
    let (service, console) = if google {
        ("Google Cloud", "https://console.cloud.google.com/auth/clients")
    } else {
        ("TikTok for Developers", "https://developers.tiktok.com/apps/")
    };
    w::wrap(ui, p, crate::tf!("Сначала зарегистрируй FastClipper в {}. Это нужно один раз для тестовой сборки.", service), w::T_HINT, false);
    if !s.setup.editing {
        let label = crate::tf!("Настроить подключение {}", s.site.name());
        if entry::brand_button(ui, s.site, &label, true).clicked() {
            s.setup.editing = true;
        }
        return;
    }
    let width = ui.available_width();
    fields::inline(ui, p, service, Some(console), width);
    if google {
        w::wrap(ui, p, crate::t("Выбери JSON клиента Google для компьютера (Desktop app)."), w::T_HINT, false);
    } else {
        w::wrap(ui, p, crate::t("В Login Kit для Desktop укажи адрес возврата"), w::T_HINT, false);
        ui.horizontal_wrapped(|ui| {
            const REDIRECT: &str = "http://127.0.0.1:*/callback/";
            w::label(ui, p, REDIRECT, w::T_HINT, false);
            if quiet(ui,p,"Копировать").clicked() { ui.ctx().copy_text(REDIRECT.into()); }
        });
        w::input(ui,p,&mut s.setup.key,"Client key",width);
        let field = egui::TextEdit::singleline(&mut s.setup.secret)
            .hint_text("Client secret").password(true).char_limit(1024)
            .desired_width(width).margin(egui::Margin::symmetric(10, 7));
        w::edit_field(ui,p,true,field);
    }
    w::wrap(ui,p,crate::t("Данные приложения зашифруются в тестовом профиле Windows. Не вводи пароль аккаунта."),w::T_HINT,true);
    let mut result = None;
    ui.horizontal_wrapped(|ui| {
        if !google && w::button(ui, p, "Сохранить", Kind::Soft).clicked() {
            result = Some(developer::save(s.site, &s.setup.key, &s.setup.secret));
        }
        if w::button(ui,p,"Выбрать JSON",Kind::Soft).clicked()
            && let Some(file)=rfd::FileDialog::new().add_filter("JSON",&["json"]).pick_file() {
            result = Some(developer::import(s.site, &file));
        }
        if quiet(ui,p,"Отмена").clicked() {
            s.setup = Default::default();
            s.error = None;
        }
    });
    if let Some(result) = result {
        match result {
            Ok(()) => {
                s.setup = Default::default();
                s.error = None;
                if let Some(config) = auth::Config::for_site(s.site) {
                    s.direct = true;
                    s.private_only = config.private_only();
                } else {
                    s.error = Some(crate::t("Не удалось открыть ключи тестового приложения.").into());
                }
            }
            Err(e) => s.error = Some(e),
        }
    }
}

#[cfg(fc_publish_dev)]
pub(super) fn forget(ui: &mut Ui, p: &Pal, s: &mut Section) {
    if developer::public_id(s.site).is_some() && quiet(ui, p, "Удалить ключи приложения").clicked() {
        match developer::clear_site(s.site) {
            Ok(()) => {
                s.direct = false;
                s.private_only = false;
                s.setup = Default::default();
                s.error = None;
            }
            Err(e) => s.error = Some(e),
        }
    }
}

pub(super) fn terms(ui: &mut Ui, p: &Pal, s: &mut Section) {
    w::wrap(ui, p, crate::t("FastClipper получит название и ID канала и сможет загружать выбранные видео после твоего подтверждения."), w::T_HINT, false);
    let width = ui.available_width();
    if let (Some(terms), Some(privacy)) = (policy_url("terms"), policy_url("privacy")) {
        ui.horizontal_wrapped(|ui|{
            fields::inline(ui,p,crate::t("Условия FastClipper"),Some(&terms),width);
            fields::inline(ui,p,crate::t("Конфиденциальность"),Some(&privacy),width);
        });
    } else {
        // A test client may run before a public site is available.
        egui::CollapsingHeader::new(crate::t("Как FastClipper использует данные")).show_unindented(ui, |ui| {
            w::wrap(ui,p,crate::t("Видео отправляется с устройства прямо на площадку. Сервис входа обменивает коды и обновляет токены. Данные входа и очередь зашифрованы в профиле Windows. Доступ можно отозвать в меню аккаунта. Публикуй только собственные материалы или те, на которые у тебя есть права."),w::T_HINT,false);
            fields::inline(ui,p,"fastclipperapp@gmail.com",Some("mailto:fastclipperapp@gmail.com"),width);
        });
    }
    if s.site == Platform::YouTube {
        ui.horizontal_wrapped(|ui| {
            fields::inline(ui,p,crate::t("Условия YouTube"),Some("https://www.youtube.com/t/terms"),width);
            fields::inline(ui,p,crate::t("Конфиденциальность Google"),Some("https://policies.google.com/privacy"),width);
        });
    }
    w::check(ui,p,&mut s.setup.accepted, "Я принимаю условия и разрешаю доступ к данным канала");
}
