use crate::identity::{AppPaths, BuildInfo, Channel};
use crate::storage;
use ring::{
    aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN},
    rand::{SecureRandom, SystemRandom},
};
use std::{
    fmt, fs, io,
    path::Path,
    sync::Arc,
};
use zeroize::Zeroizing;

pub const ENVELOPE_MAGIC: &[u8; 4] = b"LMT1";
const ENVELOPE_VERSION: u8 = 1;
const HEADER_LEN: usize = ENVELOPE_MAGIC.len() + 1 + NONCE_LEN;
const KEY_LEN: usize = 32;
#[cfg(any(target_os = "macos", test))]
const KEYCHAIN_ACCOUNT: &str = "local-storage-master-key";
#[cfg(any(target_os = "macos", test))]
const MACOS_FALLBACK_FILE: &str = "master.key.debug";
#[cfg(target_os = "windows")]
const WINDOWS_KEY_FILE: &str = "master.key.dpapi";

struct MasterKey(Zeroizing<[u8; KEY_LEN]>);

impl fmt::Debug for MasterKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MasterKey([REDACTED])")
    }
}

#[derive(Clone)]
pub struct CryptoBox {
    channel_id: String,
    key: Arc<MasterKey>,
}

impl fmt::Debug for CryptoBox {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CryptoBox")
            .field("channel_id", &self.channel_id)
            .field("key", &self.key)
            .finish()
    }
}

impl CryptoBox {
    pub fn open(paths: &AppPaths, info: &BuildInfo, rehearsal: bool) -> io::Result<Self> {
        let key_bytes = if rehearsal {
            load_or_create_file_key(&paths.config_dir.join("master.key.rehearsal"))?
        } else {
            load_platform_master_key(&paths.config_dir, &info.application_id, info.channel)?
        };
        Ok(Self {
            channel_id: info.application_id.clone(),
            key: Arc::new(MasterKey(key_bytes)),
        })
    }

    #[cfg(test)]
    pub fn for_test(config_dir: &Path, channel_id: &str) -> Self {
        let key_bytes = load_or_create_file_key(&config_dir.join("master.key.test"))
            .expect("测试目录应可创建临时主密钥");
        Self {
            channel_id: channel_id.into(),
            key: Arc::new(MasterKey(key_bytes)),
        }
    }

    pub fn is_encrypted(bytes: &[u8]) -> bool {
        bytes.starts_with(ENVELOPE_MAGIC)
    }

    pub fn encrypt(&self, purpose: &str, plaintext: &[u8]) -> io::Result<Vec<u8>> {
        let unbound = UnboundKey::new(&AES_256_GCM, &*self.key.0)
            .map_err(|_| io::Error::other("无法初始化本地加密密钥"))?;
        let key = LessSafeKey::new(unbound);
        let rng = SystemRandom::new();
        let mut nonce_bytes = [0u8; NONCE_LEN];
        rng.fill(&mut nonce_bytes)
            .map_err(|_| io::Error::other("无法生成加密随机数"))?;
        let aad = Aad::from(format!("{}:{purpose}", self.channel_id));
        let mut buffer = plaintext.to_vec();
        key.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce_bytes), aad, &mut buffer)
            .map_err(|_| io::Error::other("本地数据加密失败"))?;
        let mut out = Vec::with_capacity(HEADER_LEN + buffer.len());
        out.extend_from_slice(ENVELOPE_MAGIC);
        out.push(ENVELOPE_VERSION);
        out.extend_from_slice(&nonce_bytes);
        out.extend_from_slice(&buffer);
        Ok(out)
    }

    pub fn decrypt(&self, purpose: &str, envelope: &[u8]) -> io::Result<Zeroizing<Vec<u8>>> {
        if envelope.len() < HEADER_LEN + AES_256_GCM.tag_len() {
            return Err(invalid_data("加密数据长度无效"));
        }
        if !Self::is_encrypted(envelope) || envelope[ENVELOPE_MAGIC.len()] != ENVELOPE_VERSION {
            return Err(invalid_data("加密数据格式或版本不受支持"));
        }
        let nonce_start = ENVELOPE_MAGIC.len() + 1;
        let nonce_bytes: [u8; NONCE_LEN] = envelope[nonce_start..HEADER_LEN]
            .try_into()
            .map_err(|_| invalid_data("加密随机数无效"))?;
        let unbound = UnboundKey::new(&AES_256_GCM, &*self.key.0)
            .map_err(|_| io::Error::other("无法初始化本地解密密钥"))?;
        let key = LessSafeKey::new(unbound);
        let aad = Aad::from(format!("{}:{purpose}", self.channel_id));
        let mut buffer = Zeroizing::new(envelope[HEADER_LEN..].to_vec());
        let plaintext = key
            .open_in_place(Nonce::assume_unique_for_key(nonce_bytes), aad, &mut buffer)
            .map_err(|_| invalid_data("本地数据解密校验失败"))?;
        let len = plaintext.len();
        buffer.truncate(len);
        Ok(buffer)
    }
}

fn generate_key() -> io::Result<Zeroizing<[u8; KEY_LEN]>> {
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    SystemRandom::new()
        .fill(&mut *key)
        .map_err(|_| io::Error::other("无法生成本地主密钥"))?;
    Ok(key)
}

fn read_raw_key(path: &Path) -> io::Result<Option<Zeroizing<[u8; KEY_LEN]>>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => Zeroizing::new(bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if bytes.len() != KEY_LEN {
        return Err(invalid_data("本地密钥文件长度无效"));
    }
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    key.copy_from_slice(&bytes);
    Ok(Some(key))
}

fn load_or_create_file_key(path: &Path) -> io::Result<Zeroizing<[u8; KEY_LEN]>> {
    if let Some(existing) = read_raw_key(path)? {
        return Ok(existing);
    }
    let key = generate_key()?;
    storage::atomic_write_private(path, &*key)?;
    Ok(key)
}

#[cfg(any(target_os = "macos", test))]
enum KeychainRead {
    Found(Zeroizing<[u8; KEY_LEN]>),
    NotFound,
    Failed(io::Error),
}

#[cfg(any(target_os = "macos", test))]
fn resolve_macos_master_key(
    allow_fallback: bool,
    fallback_path: &Path,
    read_kc: impl FnOnce() -> KeychainRead,
    write_kc: impl FnOnce(&Zeroizing<[u8; KEY_LEN]>) -> io::Result<Zeroizing<[u8; KEY_LEN]>>,
) -> io::Result<Zeroizing<[u8; KEY_LEN]>> {
    match read_kc() {
        KeychainRead::Found(key) => Ok(key),
        KeychainRead::NotFound => {
            if allow_fallback {
                if let Some(existing) = read_raw_key(fallback_path)? {
                    return Ok(existing);
                }
            }
            let key = generate_key()?;
            match write_kc(&key) {
                Ok(saved) => Ok(saved),
                Err(_) if allow_fallback => {
                    storage::atomic_write_private(fallback_path, &*key)?;
                    Ok(key)
                }
                Err(error) => Err(error),
            }
        }
        KeychainRead::Failed(error) if allow_fallback => {
            load_or_create_file_key(fallback_path).map_err(|fallback_err| {
                io::Error::new(
                    fallback_err.kind(),
                    format!("钥匙串与 Debug 回退密钥均不可用：{error} / {fallback_err}"),
                )
            })
        }
        KeychainRead::Failed(error) => Err(error),
    }
}

#[cfg(target_os = "macos")]
fn load_platform_master_key(
    config_dir: &Path,
    application_id: &str,
    channel: Channel,
) -> io::Result<Zeroizing<[u8; KEY_LEN]>> {
    let allow_fallback = channel == Channel::Debug;
    let fallback_path = config_dir.join(MACOS_FALLBACK_FILE);
    resolve_macos_master_key(
        allow_fallback,
        &fallback_path,
        || macos_keychain::read(application_id, KEYCHAIN_ACCOUNT),
        |key| macos_keychain::write(application_id, KEYCHAIN_ACCOUNT, key),
    )
}

#[cfg(target_os = "windows")]
fn load_platform_master_key(
    config_dir: &Path,
    application_id: &str,
    _channel: Channel,
) -> io::Result<Zeroizing<[u8; KEY_LEN]>> {
    let path = config_dir.join(WINDOWS_KEY_FILE);
    match fs::read(&path) {
        Ok(protected) => windows_dpapi::unprotect(&protected, application_id.as_bytes()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let key = generate_key()?;
            let protected = windows_dpapi::protect(&*key, application_id.as_bytes())?;
            storage::atomic_write_private(&path, &protected)?;
            Ok(key)
        }
        Err(error) => Err(error),
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn load_platform_master_key(
    _config_dir: &Path,
    _application_id: &str,
    _channel: Channel,
) -> io::Result<Zeroizing<[u8; KEY_LEN]>> {
    Err(io::Error::other("当前平台暂不支持本地加密主密钥存储"))
}

fn invalid_data(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(target_os = "macos")]
mod macos_keychain {
    use super::{invalid_data, KeychainRead, KEY_LEN};
    use std::{ffi::c_void, io, ptr, slice};
    use zeroize::Zeroizing;

    type CFTypeRef = *const c_void;
    type CFTypeID = usize;
    type CFAllocatorRef = *const c_void;
    type CFStringRef = *const c_void;
    type CFDataRef = *const c_void;
    type CFDictionaryRef = *const c_void;
    type CFBooleanRef = *const c_void;
    type CFIndex = isize;
    type OSStatus = i32;

    const UTF8_ENCODING: u32 = 0x0800_0100;
    const ERR_SEC_SUCCESS: OSStatus = 0;
    const ERR_SEC_DUPLICATE_ITEM: OSStatus = -25299;
    const ERR_SEC_ITEM_NOT_FOUND: OSStatus = -25300;

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        static kCFAllocatorDefault: CFAllocatorRef;
        static kCFBooleanTrue: CFBooleanRef;
        static kCFTypeDictionaryKeyCallBacks: c_void;
        static kCFTypeDictionaryValueCallBacks: c_void;

        fn CFRelease(cf: CFTypeRef);
        fn CFGetTypeID(cf: CFTypeRef) -> CFTypeID;
        fn CFDataGetTypeID() -> CFTypeID;
        fn CFStringCreateWithBytes(
            alloc: CFAllocatorRef,
            bytes: *const u8,
            num_bytes: CFIndex,
            encoding: u32,
            is_external_representation: u8,
        ) -> CFStringRef;
        fn CFDataCreate(alloc: CFAllocatorRef, bytes: *const u8, length: CFIndex) -> CFDataRef;
        fn CFDataGetLength(the_data: CFDataRef) -> CFIndex;
        fn CFDataGetBytePtr(the_data: CFDataRef) -> *const u8;
        fn CFDictionaryCreate(
            alloc: CFAllocatorRef,
            keys: *const CFTypeRef,
            values: *const CFTypeRef,
            num_values: CFIndex,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> CFDictionaryRef;
    }

    #[link(name = "Security", kind = "framework")]
    extern "C" {
        static kSecClass: CFStringRef;
        static kSecClassGenericPassword: CFStringRef;
        static kSecAttrService: CFStringRef;
        static kSecAttrAccount: CFStringRef;
        static kSecValueData: CFStringRef;
        static kSecReturnData: CFStringRef;
        static kSecMatchLimit: CFStringRef;
        static kSecMatchLimitOne: CFStringRef;

        fn SecItemCopyMatching(query: CFDictionaryRef, result: *mut CFTypeRef) -> OSStatus;
        fn SecItemAdd(attributes: CFDictionaryRef, result: *mut CFTypeRef) -> OSStatus;
    }

    struct CfGuard(CFTypeRef);

    impl CfGuard {
        fn new(ptr: CFTypeRef) -> io::Result<Self> {
            if ptr.is_null() {
                Err(io::Error::other("无法创建系统钥匙串参数对象"))
            } else {
                Ok(Self(ptr))
            }
        }

        fn as_ptr(&self) -> CFTypeRef {
            self.0
        }
    }

    impl Drop for CfGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CFRelease(self.0) };
            }
        }
    }

    fn cf_string(value: &str) -> io::Result<CfGuard> {
        let raw = unsafe {
            CFStringCreateWithBytes(
                kCFAllocatorDefault,
                value.as_ptr(),
                value.len() as CFIndex,
                UTF8_ENCODING,
                0,
            )
        };
        CfGuard::new(raw)
    }

    fn cf_data(bytes: &[u8]) -> io::Result<CfGuard> {
        let raw = unsafe {
            CFDataCreate(
                kCFAllocatorDefault,
                bytes.as_ptr(),
                bytes.len() as CFIndex,
            )
        };
        CfGuard::new(raw)
    }

    fn cf_dict(pairs: &[(CFTypeRef, CFTypeRef)]) -> io::Result<CfGuard> {
        let keys: Vec<CFTypeRef> = pairs.iter().map(|(k, _)| *k).collect();
        let values: Vec<CFTypeRef> = pairs.iter().map(|(_, v)| *v).collect();
        let raw = unsafe {
            CFDictionaryCreate(
                kCFAllocatorDefault,
                keys.as_ptr(),
                values.as_ptr(),
                pairs.len() as CFIndex,
                &kCFTypeDictionaryKeyCallBacks,
                &kCFTypeDictionaryValueCallBacks,
            )
        };
        CfGuard::new(raw)
    }

    fn keychain_error(action: &str, status: OSStatus) -> io::Error {
        io::Error::other(format!("macOS 钥匙串{action}失败（状态码 {status}）"))
    }

    // 仅使用传统登录钥匙串（不设置 kSecUseDataProtectionKeychain），兼容 ad-hoc 签名构建。
    pub(super) fn read(service: &str, account: &str) -> KeychainRead {
        let Ok(cf_service) = cf_string(service) else {
            return KeychainRead::Failed(io::Error::other("无法构造钥匙串服务标识"));
        };
        let Ok(cf_account) = cf_string(account) else {
            return KeychainRead::Failed(io::Error::other("无法构造钥匙串账号标识"));
        };
        let query_res = unsafe {
            cf_dict(&[
                (kSecClass, kSecClassGenericPassword),
                (kSecAttrService, cf_service.as_ptr()),
                (kSecAttrAccount, cf_account.as_ptr()),
                (kSecReturnData, kCFBooleanTrue),
                (kSecMatchLimit, kSecMatchLimitOne),
            ])
        };
        let Ok(query) = query_res else {
            return KeychainRead::Failed(io::Error::other("无法构造钥匙串查询"));
        };
        let mut result: CFTypeRef = ptr::null();
        let status = unsafe { SecItemCopyMatching(query.as_ptr(), &mut result) };
        if status == ERR_SEC_ITEM_NOT_FOUND {
            return KeychainRead::NotFound;
        }
        if status != ERR_SEC_SUCCESS {
            return KeychainRead::Failed(keychain_error("读取", status));
        }
        let Ok(guard) = CfGuard::new(result) else {
            return KeychainRead::Failed(io::Error::other("钥匙串返回空密钥"));
        };
        if unsafe { CFGetTypeID(guard.as_ptr()) != CFDataGetTypeID() } {
            return KeychainRead::Failed(invalid_data("钥匙串返回的密钥类型无效"));
        }
        let len = unsafe { CFDataGetLength(guard.as_ptr()) };
        if len != KEY_LEN as CFIndex {
            return KeychainRead::Failed(invalid_data("钥匙串中的本地密钥长度无效"));
        }
        let ptr = unsafe { CFDataGetBytePtr(guard.as_ptr()) };
        if ptr.is_null() {
            return KeychainRead::Failed(invalid_data("钥匙串中的本地密钥内容为空"));
        }
        let mut key = Zeroizing::new([0u8; KEY_LEN]);
        let raw = unsafe { slice::from_raw_parts(ptr, KEY_LEN) };
        key.copy_from_slice(raw);
        KeychainRead::Found(key)
    }

    pub(super) fn write(
        service: &str,
        account: &str,
        key: &Zeroizing<[u8; KEY_LEN]>,
    ) -> io::Result<Zeroizing<[u8; KEY_LEN]>> {
        let cf_service = cf_string(service)?;
        let cf_account = cf_string(account)?;
        let cf_value = cf_data(&**key)?;
        let attributes = unsafe {
            cf_dict(&[
                (kSecClass, kSecClassGenericPassword),
                (kSecAttrService, cf_service.as_ptr()),
                (kSecAttrAccount, cf_account.as_ptr()),
                (kSecValueData, cf_value.as_ptr()),
            ])
        }?;
        let status = unsafe { SecItemAdd(attributes.as_ptr(), ptr::null_mut()) };
        if status == ERR_SEC_SUCCESS {
            return Ok(key.clone());
        }
        // 并发创建竞态时绝不覆盖已有主密钥，改为读取并返回已有条目以保护既有密文。
        if status == ERR_SEC_DUPLICATE_ITEM {
            return match read(service, account) {
                KeychainRead::Found(existing) => Ok(existing),
                KeychainRead::NotFound => Err(keychain_error("写入", status)),
                KeychainRead::Failed(error) => Err(error),
            };
        }
        Err(keychain_error("写入", status))
    }
}

#[cfg(target_os = "windows")]
mod windows_dpapi {
    use super::{invalid_data, KEY_LEN};
    use std::{io, slice};
    use windows::{
        core::PCWSTR,
        Win32::{
            Foundation::{LocalFree, HLOCAL},
            Security::Cryptography::{
                CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN,
                CRYPT_INTEGER_BLOB,
            },
        },
    };
    use zeroize::{Zeroize, Zeroizing};

    pub(super) fn protect(plaintext: &[u8], entropy: &[u8]) -> io::Result<Vec<u8>> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(plaintext.len()).map_err(|_| invalid_data("密钥长度溢出"))?,
            pbData: plaintext.as_ptr().cast_mut(),
        };
        let entropy_blob = CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(entropy.len()).map_err(|_| invalid_data("密钥熵长度溢出"))?,
            pbData: entropy.as_ptr().cast_mut(),
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        unsafe {
            CryptProtectData(
                &input,
                PCWSTR::null(),
                Some(&entropy_blob),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
            .map_err(|error| io::Error::other(format!("Windows DPAPI 加密主密钥失败：{error}")))?;
        }
        let result = if output.pbData.is_null() {
            Err(io::Error::other("Windows DPAPI 返回空数据"))
        } else {
            let bytes = unsafe { slice::from_raw_parts(output.pbData, output.cbData as usize) };
            Ok(bytes.to_vec())
        };
        if !output.pbData.is_null() {
            unsafe {
                let _ = LocalFree(Some(HLOCAL(output.pbData.cast())));
            }
        }
        result
    }

    pub(super) fn unprotect(protected: &[u8], entropy: &[u8]) -> io::Result<Zeroizing<[u8; KEY_LEN]>> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(protected.len())
                .map_err(|_| invalid_data("受保护密钥长度溢出"))?,
            pbData: protected.as_ptr().cast_mut(),
        };
        let entropy_blob = CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(entropy.len()).map_err(|_| invalid_data("密钥熵长度溢出"))?,
            pbData: entropy.as_ptr().cast_mut(),
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        unsafe {
            CryptUnprotectData(
                &input,
                None,
                Some(&entropy_blob),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
            .map_err(|error| io::Error::other(format!("Windows DPAPI 解密主密钥失败：{error}")))?;
        }
        let result = if output.pbData.is_null() || output.cbData as usize != KEY_LEN {
            Err(invalid_data("Windows DPAPI 解密后的主密钥无效"))
        } else {
            let raw = unsafe { slice::from_raw_parts_mut(output.pbData, output.cbData as usize) };
            let mut key = Zeroizing::new([0u8; KEY_LEN]);
            key.copy_from_slice(raw);
            raw.zeroize();
            Ok(key)
        };
        if !output.pbData.is_null() {
            unsafe {
                let _ = LocalFree(Some(HLOCAL(output.pbData.cast())));
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn encrypts_decrypts_and_rejects_tampering_or_wrong_aad() {
        let dir = TempDir::new().unwrap();
        let crypto = CryptoBox::for_test(dir.path(), "student.qlu.toolbox.debug");
        let plaintext = b"{\"courses\":[\"synthetic\"]}";
        let ciphertext = crypto.encrypt("schedules", plaintext).unwrap();

        assert!(CryptoBox::is_encrypted(&ciphertext));
        assert!(!ciphertext.windows(9).any(|w| w == b"synthetic"));
        assert_eq!(&*crypto.decrypt("schedules", &ciphertext).unwrap(), plaintext);

        // Wrong purpose AAD must fail.
        assert!(crypto.decrypt("credit-plan-snapshot", &ciphertext).is_err());

        // Wrong channel AAD with the same key must fail.
        let other_channel = CryptoBox {
            channel_id: "student.qlu.toolbox".into(),
            key: Arc::clone(&crypto.key),
        };
        assert!(other_channel.decrypt("schedules", &ciphertext).is_err());

        // Flip nonce, ciphertext and tag bytes.
        for index in [ENVELOPE_MAGIC.len() + 1, HEADER_LEN, ciphertext.len() - 1] {
            let mut tampered = ciphertext.clone();
            tampered[index] ^= 0x01;
            assert!(crypto.decrypt("schedules", &tampered).is_err());
        }

        // Truncated or wrong magic must fail.
        assert!(crypto.decrypt("schedules", b"LMT1").is_err());
        let mut wrong_magic = ciphertext;
        wrong_magic[0] = b'X';
        assert!(crypto.decrypt("schedules", &wrong_magic).is_err());

        // Debug representation must redact key material.
        assert!(format!("{crypto:?}").contains("[REDACTED]"));
    }

    #[test]
    fn macos_key_policy_never_falls_back_for_stable_or_alpha_and_reuses_debug_fallback() {
        let dir = TempDir::new().unwrap();
        let fallback = dir.path().join(MACOS_FALLBACK_FILE);

        // Stable/Alpha (allow_fallback=false): Keychain failure MUST error and never create fallback file.
        let stable_err = resolve_macos_master_key(
            false,
            &fallback,
            || KeychainRead::Failed(io::Error::other("keychain locked")),
            |_| panic!("should not write when read failed"),
        );
        assert!(stable_err.is_err());
        assert!(!fallback.exists());

        let stable_write_err = resolve_macos_master_key(
            false,
            &fallback,
            || KeychainRead::NotFound,
            |_| Err(io::Error::other("write denied")),
        );
        assert!(stable_write_err.is_err());
        assert!(!fallback.exists());

        // Debug (allow_fallback=true): falls back to 0600 file and reuses same key across restarts.
        let first = resolve_macos_master_key(
            true,
            &fallback,
            || KeychainRead::Failed(io::Error::other("unsigned debug")),
            |_| Err(io::Error::other("write denied")),
        )
        .unwrap();
        assert!(fallback.exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&fallback).unwrap().permissions().mode() & 0o777, 0o600);
        }

        let second = resolve_macos_master_key(
            true,
            &fallback,
            || KeychainRead::NotFound,
            |key| Ok(key.clone()),
        )
        .unwrap();
        assert_eq!(*first, *second);
    }
}
