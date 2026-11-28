//! Declarative SidebarPanel, StatusBadge, Login Modal, Direct Target Modal,
//! Backend Instance Modal, and dynamic `SourceDescriptor` builders.

use crate::auth::{BackendMode, Preferences, StoredSession, height_label};
use iris_plugin_sdk::api::{
    ButtonSpec, PluginModal, SelectOption, SidebarPanel, SidebarSection, StatusBadge, Widget,
    v2::{HostCommand, source::SourceDescriptor},
};

pub fn sync_window_ui(
    session: &StoredSession,
    prefs: &Preferences,
    active_video_id: Option<&str>,
    skip_count: usize,
    has_private_grant: bool,
) -> Vec<HostCommand> {
    let status_text = if active_video_id.is_some() && prefs.sponsorblock_enabled && skip_count > 0 {
        format!("YouTube · 跳过 {skip_count} 段")
    } else if prefs.preferred_height == 0 {
        "YouTube · 纯音频".into()
    } else {
        format!("YouTube · {}", height_label(prefs.preferred_height))
    };

    let badge = StatusBadge {
        id: "yt_status".into(),
        text: status_text,
        tooltip: Some("点击开关 YouTube SponsorBlock 广告跳过标注".into()),
        accent: active_video_id.is_some() && prefs.sponsorblock_enabled,
        action_id: Some("toggle_sponsorblock".into()),
    };

    let mut account_widgets = Vec::new();
    if session.is_authenticated() {
        let name = session
            .account_name
            .as_deref()
            .unwrap_or(if !session.access_token.is_empty() {
                "OAuth 已授权"
            } else {
                "Cookie 已登录"
            });
        account_widgets.push(Widget::Stat {
            label: "当前状态".into(),
            value: name.to_owned(),
            accent: true,
        });
        account_widgets.push(Widget::ButtonGroup {
            buttons: vec![
                ButtonSpec {
                    label: "更新凭据".into(),
                    action_id: "login".into(),
                    icon: None,
                    accent: false,
                },
                ButtonSpec {
                    label: "退出登录".into(),
                    action_id: "logout".into(),
                    icon: None,
                    accent: false,
                },
            ],
        });
    } else {
        account_widgets.push(Widget::Label {
            text: "未登录（默认通过 ANDROID_VR / IOS InnerTube 免登录直连 4K60 与直播；导入 Cookie 或 OAuth 令牌后可解锁订阅动态、个人片单与观看历史）".into(),
            muted: true,
            mono: false,
        });
        account_widgets.push(Widget::Button {
            label: "Cookie / 令牌登录…".into(),
            action_id: "login".into(),
            icon: None,
            accent: true,
        });
    }

    let quick_section = SidebarSection {
        heading: "直达打开".into(),
        widgets: vec![
            Widget::Input {
                id: "quick_target".into(),
                label: Some("视频 ID / YouTube 链接 / 播放列表 PL… / 频道 @…".into()),
                value: String::new(),
                placeholder: "例如 dQw4w9WgXcQ 或 https://youtu.be/...".into(),
                secret: false,
                action_id: Some("open_quick_target".into()),
            },
            Widget::Button {
                label: "打开链接 / ID 输入窗…".into(),
                action_id: "open_target".into(),
                icon: None,
                accent: false,
            },
        ],
    };

    let playback_section = SidebarSection {
        heading: "画质与播放增强".into(),
        widgets: vec![
            Widget::Select {
                id: "preferred_height".into(),
                label: Some(format!(
                    "默认最高画质（当前：{}）",
                    height_label(prefs.preferred_height)
                )),
                selected: prefs.preferred_height.to_string(),
                options: vec![
                    opt("2160", "4K (2160P)"),
                    opt("1440", "2K (1440P)"),
                    opt("1080", "1080P FHD"),
                    opt("720", "720P HD"),
                    opt("480", "480P SD"),
                    opt("0", "纯音频模式"),
                ],
                action_id: Some("set_preferred_height".into()),
            },
            Widget::Select {
                id: "preferred_codec".into(),
                label: Some("首选视频编码".into()),
                selected: prefs.preferred_codec.clone(),
                options: vec![
                    opt("vp9", "VP9（推荐，兼容性与 4K 最佳）"),
                    opt("av1", "AV1（高压缩比）"),
                    opt("avc", "AVC / H.264"),
                ],
                action_id: Some("set_preferred_codec".into()),
            },
            Widget::Toggle {
                id: "sponsorblock_enabled".into(),
                label: "启用 SponsorBlock 广告/片头跳过区间".into(),
                checked: prefs.sponsorblock_enabled,
                action_id: Some("set_sponsorblock_enabled".into()),
            },
            Widget::Toggle {
                id: "subtitles_enabled".into(),
                label: "自动挂载 YouTube 多语言字幕 (WebVTT)".into(),
                checked: prefs.subtitles_enabled,
                action_id: Some("set_subtitles_enabled".into()),
            },
            Widget::Select {
                id: "preferred_sub_lang".into(),
                label: Some("首选字幕语言".into()),
                selected: prefs.preferred_sub_lang.clone(),
                options: vec![
                    opt("zh-Hans", "简体中文 (zh-Hans)"),
                    opt("zh-Hant", "繁體中文 (zh-Hant)"),
                    opt("en", "English (en)"),
                    opt("ja", "日本語 (ja)"),
                    opt("all", "全部可用轨道（最多 4 条）"),
                ],
                action_id: Some("set_preferred_sub_lang".into()),
            },
        ],
    };

    let mut backend_widgets = vec![
        Widget::Select {
            id: "backend_mode".into(),
            label: Some(format!("解析引擎（{}）", prefs.backend_mode.label())),
            selected: prefs.backend_mode.as_str().into(),
            options: vec![
                opt("auto", "自动（InnerTube 优先 + 实例容灾）"),
                opt("innertube", "仅直连 YouTube InnerTube"),
                opt("piped", "优先使用 Piped API 实例"),
                opt("invidious", "优先使用 Invidious API 实例"),
            ],
            action_id: Some("set_backend_mode".into()),
        },
        Widget::Stat {
            label: "备用/自建实例".into(),
            value: prefs.custom_instance.clone(),
            accent: has_private_grant,
        },
    ];
    if has_private_grant {
        backend_widgets.push(Widget::Label {
            text: "已获得宿主私网/自定义端口 Origin 授权".into(),
            muted: true,
            mono: false,
        });
    }
    backend_widgets.push(Widget::Button {
        label: "配置实例与分区国家码…".into(),
        action_id: "configure_backend".into(),
        icon: None,
        accent: false,
    });

    let panel = SidebarPanel {
        title: "YouTube".into(),
        sections: vec![
            SidebarSection {
                heading: "账号与身份".into(),
                widgets: account_widgets,
            },
            quick_section,
            playback_section,
            SidebarSection {
                heading: "解析后端与容灾实例".into(),
                widgets: backend_widgets,
            },
        ],
        timer: None,
    };

    vec![
        HostCommand::SetSidebar {
            panel: Some(Box::new(panel)),
        },
        HostCommand::SetStatus {
            badge: Some(Box::new(badge)),
        },
    ]
}

pub fn build_login_modal(current_name: Option<&str>) -> PluginModal {
    PluginModal {
        id: "yt_login".into(),
        title: "登录 YouTube 账号".into(),
        subtitle: Some(
            "凭据加密存储于 macOS 钥匙串 / Windows 凭据管理器，绝不写入明文文件；支持浏览器 Cookie、Netscape cookies.txt 或 OAuth Bearer 令牌".into(),
        ),
        widgets: vec![
            Widget::Input {
                id: "credential".into(),
                label: Some("YouTube Cookie（需含 SAPISID 或 __Secure-3PAPISID）或 Bearer 令牌".into()),
                value: String::new(),
                placeholder: "SAPISID=xxx; __Secure-1PSID=yyy; SID=zzz 或 Bearer ya29...".into(),
                secret: true,
                action_id: None,
            },
            Widget::Input {
                id: "account_label".into(),
                label: Some("备注名称（可选，未填则自动向 YouTube 查询频道昵称）".into()),
                value: current_name.unwrap_or("").to_owned(),
                placeholder: "例如：主账号".into(),
                secret: false,
                action_id: None,
            },
        ],
        submit_label: Some("保存并验证".into()),
        cancel_label: Some("取消".into()),
        timer: None,
    }
}

pub fn build_target_modal() -> PluginModal {
    PluginModal {
        id: "yt_open_target".into(),
        title: "直达打开 YouTube 媒体 / 片单 / 频道".into(),
        subtitle: Some(
            "支持 11 位视频 ID、youtube.com / youtu.be / shorts / live 链接、PL 片单号或 @handle / UC 频道号；提交后将置顶到「YouTube · 首页与搜索」便于一键打开，也可通过 Ctrl+U / ⌘U 直接粘贴链接起播".into(),
        ),
        widgets: vec![Widget::Input {
            id: "target".into(),
            label: Some("目标链接或编号".into()),
            value: String::new(),
            placeholder: "https://www.youtube.com/watch?v=dQw4w9WgXcQ 或 PL... 或 @mkbhd".into(),
            secret: false,
            action_id: None,
        }],
        submit_label: Some("置顶到首页目录".into()),
        cancel_label: Some("取消".into()),
        timer: None,
    }
}

pub fn build_backend_modal(prefs: &Preferences) -> PluginModal {
    PluginModal {
        id: "yt_backend".into(),
        title: "配置 YouTube 解析后端与实例".into(),
        subtitle: Some(
            "支持公共或自建内网 Piped / Invidious 实例（若填入局域网 IP 或 HTTP 地址，宿主将自动弹出一次性私网 Origin 授权确认单）".into(),
        ),
        widgets: vec![
            Widget::Select {
                id: "mode".into(),
                label: Some("首选解析模式".into()),
                selected: prefs.backend_mode.as_str().into(),
                options: vec![
                    opt(BackendMode::Auto.as_str(), BackendMode::Auto.label()),
                    opt(BackendMode::InnerTube.as_str(), BackendMode::InnerTube.label()),
                    opt(BackendMode::Piped.as_str(), BackendMode::Piped.label()),
                    opt(BackendMode::Invidious.as_str(), BackendMode::Invidious.label()),
                ],
                action_id: None,
            },
            Widget::Input {
                id: "instance".into(),
                label: Some("Piped / Invidious API 基地址".into()),
                value: prefs.custom_instance.clone(),
                placeholder: "https://pipedapi.kavin.rocks 或 http://192.168.1.50:3000".into(),
                secret: false,
                action_id: None,
            },
            Widget::Input {
                id: "region".into(),
                label: Some("热门趋势国家/地区代码（ISO 3166-1 两位字母）".into()),
                value: prefs.region.clone(),
                placeholder: "US / JP / HK / TW / GB".into(),
                secret: false,
                action_id: None,
            },
        ],
        submit_label: Some("保存配置".into()),
        cancel_label: Some("取消".into()),
        timer: None,
    }
}

pub fn sync_sources(authenticated: bool) -> HostCommand {
    let src = |id: &str, name: &str, subtitle: &str, icon: &str, search: bool, auth: bool| {
        SourceDescriptor {
            id: id.into(),
            name: name.into(),
            subtitle: Some(subtitle.into()),
            icon: Some(icon.into()),
            badge: Some("YouTube".into()),
            supports_search: search,
            requires_auth: auth && !authenticated,
            auth_command_id: auth.then(|| "login".into()),
            configurable: false,
            removable: false,
        }
    };
    HostCommand::SetSources {
        sources: vec![
            src(
                "home",
                "YouTube · 首页与搜索",
                "首页推荐流与全站视频 / 直播 / 片单 / 频道检索",
                "video",
                true,
                false,
            ),
            src(
                "trending",
                "YouTube · 热门趋势",
                "全球及分区时下流行视频榜单",
                "video",
                true,
                false,
            ),
            src(
                "subscriptions",
                "YouTube · 订阅动态",
                "已订阅频道最新发布（需登录）",
                "video",
                false,
                true,
            ),
            src(
                "playlists",
                "YouTube · 收藏与片单",
                "稍后观看、顶过的视频与个人片单库（需登录）",
                "folder",
                true,
                true,
            ),
            src(
                "history",
                "YouTube · 观看历史",
                "账号云端观看记录游标浏览（需登录）",
                "video",
                false,
                true,
            ),
            src(
                "live",
                "YouTube · 正在直播",
                "热门直播间与实时频道流检索",
                "globe",
                true,
                false,
            ),
        ],
    }
}

pub fn refresh_all_sources() -> Vec<HostCommand> {
    [
        "home",
        "trending",
        "subscriptions",
        "playlists",
        "history",
        "live",
    ]
    .into_iter()
    .map(|sid| HostCommand::RefreshSource {
        source_id: sid.into(),
    })
    .collect()
}

pub fn toast(msg: impl Into<String>) -> HostCommand {
    HostCommand::ShowToast {
        message: msg.into(),
    }
}

fn opt(value: &str, label: &str) -> SelectOption {
    SelectOption {
        value: value.into(),
        label: label.into(),
    }
}
