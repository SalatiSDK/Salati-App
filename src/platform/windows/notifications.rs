//! Native, silent Windows toasts with Salati's own identity and a bounded lifetime.
use std::{
    error::Error,
    marker::PhantomData,
    mem::ManuallyDrop,
    path::PathBuf,
    rc::Rc,
    time::{SystemTime, UNIX_EPOCH},
};
use windows::{
    Data::Xml::Dom::XmlDocument,
    Foundation::{DateTime, IReference, PropertyValue, TypedEventHandler},
    UI::Notifications::{
        NotificationMirroring, NotificationSetting, ToastFailedEventArgs, ToastNotification,
        ToastNotificationManager, ToastNotifier,
    },
    Win32::{
        Foundation::{
            APPMODEL_ERROR_NO_APPLICATION, APPMODEL_ERROR_NO_PACKAGE, ERROR_INSUFFICIENT_BUFFER,
            PROPERTYKEY, RPC_E_CHANGED_MODE,
        },
        Storage::Packaging::Appx::GetCurrentApplicationUserModelId,
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile,
                StructuredStorage::{
                    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
                },
            },
            Registry::{
                HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
                RegCloseKey, RegCreateKeyExW, RegSetValueExW,
            },
            Variant::VT_LPWSTR,
            WinRT::{RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize},
        },
        UI::Shell::{
            IShellLinkW, PropertiesSystem::IPropertyStore, SHStrDupW,
            SetCurrentProcessExplicitAppUserModelID, ShellLink,
        },
    },
    core::{GUID, HSTRING, IInspectable, Interface, PCWSTR, PWSTR, w},
};

pub type NotifyResult<T> = Result<T, Box<dyn Error>>;
const DEVELOPMENT_ID: &str = "SLT4.Salati.Development";
const TAG: &str = "foundation";
const GROUP: &str = "salati-probe";

struct Apartment {
    owned: bool,
    _thread_bound: PhantomData<Rc<()>>,
}
impl Apartment {
    fn new() -> windows::core::Result<Self> {
        super::winrt::keep_mta_alive()?;
        // SAFETY: initialization is paired with RoUninitialize on this same thread.
        let owned = match unsafe { RoInitialize(RO_INIT_SINGLETHREADED) } {
            Ok(()) => true,
            Err(error) if error.code() == RPC_E_CHANGED_MODE => false, // reuse an existing apartment
            Err(error) => return Err(error),
        };
        Ok(Self {
            owned,
            _thread_bound: PhantomData,
        })
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.owned {
            unsafe { RoUninitialize() };
        }
    }
}

struct RegistryKey(HKEY);
impl Drop for RegistryKey {
    fn drop(&mut self) {
        // SAFETY: the key is owned by this guard.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

fn packaged_id() -> NotifyResult<Option<String>> {
    let mut length = 0;
    // SAFETY: first call only queries the required UTF-16 buffer length.
    let status = unsafe { GetCurrentApplicationUserModelId(&mut length, None) };
    if status == APPMODEL_ERROR_NO_APPLICATION || status == APPMODEL_ERROR_NO_PACKAGE {
        return Ok(None);
    }
    if status != ERROR_INSUFFICIENT_BUFFER {
        status.ok()?;
        return Err("Unexpected empty application identity".into());
    }
    if length == 0 || length > 1024 {
        return Err("Unexpected application identity length".into());
    }
    let mut buffer = vec![0_u16; length as usize];
    unsafe { GetCurrentApplicationUserModelId(&mut length, Some(PWSTR(buffer.as_mut_ptr()))) }
        .ok()?;
    let end = buffer
        .iter()
        .position(|value| *value == 0)
        .unwrap_or(buffer.len());
    Ok(Some(String::from_utf16(&buffer[..end])?))
}

/// Explicit developer setup, never invoked by normal notification requests.
/// Writes only Salati's own per-user Start Menu shortcut and identity key.
pub fn register_development_identity() -> NotifyResult<PathBuf> {
    if packaged_id()?.is_some() {
        return Err(
            "MSIX already supplies an application identity; no development shortcut needed".into(),
        );
    }
    let _apartment = Apartment::new()?;
    let programs = PathBuf::from(std::env::var_os("APPDATA").ok_or("APPDATA is unavailable")?)
        .join(r"Microsoft\Windows\Start Menu\Programs");
    if !programs.is_dir() {
        return Err("The current user's Start Menu Programs folder is unavailable".into());
    }
    let shortcut = programs.join("Salati Development (SLT4).lnk");
    let executable = std::env::current_exe()?;
    // SAFETY: all COM objects remain on this apartment thread. ShellLink and
    // SetValue copy their input. SHStrDupW allocates with the COM allocator;
    // PROPVARIANT's Drop calls PropVariantClear and owns that string.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(executable.as_os_str()))?;
        link.SetArguments(w!(""))?;
        link.SetDescription(w!("Salati development foundation — not prayer times"))?;
        let properties: IPropertyStore = link.cast()?;
        let value = PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                    vt: VT_LPWSTR,
                    Anonymous: PROPVARIANT_0_0_0 {
                        pwszVal: SHStrDupW(&HSTRING::from(DEVELOPMENT_ID))?,
                    },
                    ..Default::default()
                }),
            },
        };
        let app_id_key = PROPERTYKEY {
            fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
            pid: 5,
        };
        properties.SetValue(&app_id_key, &value)?;
        properties.Commit()?;
        let file: IPersistFile = link.cast()?;
        file.Save(&HSTRING::from(shortcut.as_os_str()), true)?;
    }
    let path = HSTRING::from(format!(
        "Software\\Classes\\AppUserModelId\\{DEVELOPMENT_ID}"
    ));
    let mut key = HKEY::default();
    // SAFETY: creates only Salati's own per-user identity key, with write-value access.
    unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &path,
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        )
    }
    .ok()?;
    let key = RegistryKey(key);
    let name: Vec<u8> = "Salati — صلاتي (تطوير)"
        .encode_utf16()
        .chain(Some(0))
        .flat_map(u16::to_le_bytes)
        .collect();
    unsafe { RegSetValueExW(key.0, w!("DisplayName"), None, REG_SZ, Some(&name)) }.ok()?;
    Ok(shortcut)
}

fn payload(title: &str, body: &str) -> NotifyResult<XmlDocument> {
    if title.chars().count() > 128
        || body.chars().count() > 2000
        || title.contains('\0')
        || body.contains('\0')
    {
        return Err("Notification text exceeds supported bounds".into());
    }
    let document = XmlDocument::new()?;
    document.LoadXml(&HSTRING::from(
        "<toast><visual><binding template=\"ToastGeneric\"><text/><text/></binding></visual><audio silent=\"true\"/></toast>"
    ))?;
    let texts = document.GetElementsByTagName(&HSTRING::from("text"))?;
    texts
        .Item(0)?
        .AppendChild(&document.CreateTextNode(&HSTRING::from(title))?)?;
    texts
        .Item(1)?
        .AppendChild(&document.CreateTextNode(&HSTRING::from(body))?)?;
    Ok(document)
}

struct ActiveToast {
    notification: ToastNotification,
    activated: i64,
    failed: i64,
}
impl Drop for ActiveToast {
    fn drop(&mut self) {
        let _ = self.notification.RemoveActivated(self.activated);
        let _ = self.notification.RemoveFailed(self.failed);
    }
}

pub struct Notifications {
    notifier: ToastNotifier,
    last: Option<ActiveToast>,
    app_id: String,
    _apartment: Apartment, // must outlive every WinRT field above
}

impl Notifications {
    pub fn new() -> NotifyResult<Self> {
        let apartment = Apartment::new()?;
        let app_id = if let Some(id) = packaged_id()? {
            id
        } else {
            unsafe { SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(DEVELOPMENT_ID)) }?;
            DEVELOPMENT_ID.to_string()
        };
        let notifier =
            ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(&app_id))?;
        Ok(Self {
            notifier,
            last: None,
            app_id,
            _apartment: apartment,
        })
    }

    pub fn allowed(&self) -> NotifyResult<Option<bool>> {
        self.permission()
    }

    fn permission(&self) -> NotifyResult<Option<bool>> {
        match self.notifier.Setting() {
            Ok(value) => Ok(Some(value == NotificationSetting::Enabled)),
            Err(error) if error.code() == windows::core::HRESULT::from_win32(1168) => {
                // An unpackaged identity can have no settings record before its
                // first toast. This is UNKNOWN, never evidence of permission.
                // Only this explicit manual probe may try Show; Windows still
                // enforces every system/user block.
                eprintln!(
                    "Windows has no notification settings record for {}",
                    self.app_id
                );
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }

    pub fn app_id(&self) -> &str {
        &self.app_id
    }

    pub fn show_probe(
        &mut self,
        activated: impl Fn() + Send + Sync + 'static,
        failed: impl Fn(String) + Send + Sync + 'static,
    ) -> NotifyResult<()> {
        if self.permission()? == Some(false) {
            return Err("Windows notification settings do not allow this application".into());
        }
        self.clear();
        let document = payload(
            "صلاتي — إشعار تجريبي",
            "هذا اختبار إشعار Windows، وليس موعد صلاة.",
        )?;
        let notification = ToastNotification::CreateToastNotification(&document)?;
        notification.SetTag(&HSTRING::from(TAG))?;
        notification.SetGroup(&HSTRING::from(GROUP))?;
        notification.SetNotificationMirroring(NotificationMirroring::Disabled)?;
        let ticks = (SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() + 11_644_473_600 + 30)
            * 10_000_000;
        let expiry: IReference<DateTime> = PropertyValue::CreateDateTime(DateTime {
            UniversalTime: i64::try_from(ticks)?,
        })?
        .cast()?;
        notification.SetExpirationTime(&expiry)?;
        let activated_token = notification.Activated(&TypedEventHandler::<
            ToastNotification,
            IInspectable,
        >::new(move |_, _| {
            activated();
            Ok(())
        }))?;
        let failed_token = notification.Failed(&TypedEventHandler::<
            ToastNotification,
            ToastFailedEventArgs,
        >::new(move |_, args| {
            let message = args
                .as_ref()
                .and_then(|args| args.ErrorCode().ok())
                .map(|code| format!("{code:?}"))
                .unwrap_or_else(|| "Windows rejected the toast".into());
            failed(message);
            Ok(())
        }))?;
        self.last = Some(ActiveToast {
            notification,
            activated: activated_token,
            failed: failed_token,
        });
        self.notifier.Show(
            &self
                .last
                .as_ref()
                .expect("Toast retained before Show")
                .notification,
        )?;
        Ok(())
    }

    /// Integration probe only: history receipt is separate from banner visibility.
    pub fn probe_in_history(&self) -> NotifyResult<bool> {
        let history =
            ToastNotificationManager::History()?.GetHistoryWithId(&HSTRING::from(&self.app_id))?;
        for toast in history {
            if toast.Tag()? == TAG && toast.Group()? == GROUP {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn clear(&mut self) {
        if let Some(toast) = self.last.take() {
            let _ = self.notifier.Hide(&toast.notification);
            if let Ok(history) = ToastNotificationManager::History() {
                let _ = history.RemoveGroupedTagWithId(
                    &HSTRING::from(TAG),
                    &HSTRING::from(GROUP),
                    &HSTRING::from(&self.app_id),
                );
            }
        }
    }
}

impl Drop for Notifications {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_xml_keeps_arabic_and_markup_as_text_and_silences_toast_audio() {
        let _apartment = Apartment::new().unwrap();
        let document = payload("صلاتي <موعد> & اختبار", "\"نص\" <audio src='x'/>").unwrap();
        let nodes = document
            .GetElementsByTagName(&HSTRING::from("text"))
            .unwrap();
        assert_eq!(
            nodes.Item(0).unwrap().InnerText().unwrap(),
            HSTRING::from("صلاتي <موعد> & اختبار")
        );
        assert_eq!(
            nodes.Item(1).unwrap().InnerText().unwrap(),
            HSTRING::from("\"نص\" <audio src='x'/>")
        );
        let audio = document
            .GetElementsByTagName(&HSTRING::from("audio"))
            .unwrap();
        assert_eq!(audio.Length().unwrap(), 1);
        assert!(
            document
                .GetXml()
                .unwrap()
                .to_string_lossy()
                .contains("silent=\"true\"")
        );
    }

    #[test]
    fn rejects_oversized_and_nul_notification_text() {
        let _apartment = Apartment::new().unwrap();
        assert!(payload(&"a".repeat(129), "body").is_err());
        assert!(payload("title", &"a".repeat(2001)).is_err());
        assert!(payload("title", "bad\0text").is_err());
    }
}
