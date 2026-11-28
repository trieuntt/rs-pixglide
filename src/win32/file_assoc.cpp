#include "win32/file_assoc.hpp"
#include "win32/win_utils.hpp"
#include "core/types.hpp"

#include <windows.h>
#include <shellapi.h>
#include <shlobj.h>

#include <algorithm>
#include <unordered_map>

namespace viewra::win32 {
namespace {

std::wstring normalize_ext(std::wstring_view ext) {
    std::wstring s = to_lower_ascii(ext);
    while (!s.empty() && s.front() == L' ') s.erase(s.begin());
    while (!s.empty() && s.back() == L' ') s.pop_back();
    if (s.empty()) return {};
    if (s.front() != L'.') s.insert(s.begin(), L'.');
    return s;
}

std::vector<std::wstring> normalize_ext_list(const std::vector<std::wstring>& list) {
    std::vector<std::wstring> out;
    std::set<std::wstring> seen;
    for (const auto& raw : list) {
        std::wstring ext = normalize_ext(raw);
        if (is_supported_extension(ext) && seen.insert(ext).second) {
            out.push_back(std::move(ext));
        }
    }
    return out;
}

void set_reg_sz(const std::wstring& key_path, const std::wstring& value_name, const std::wstring& data) {
    UniqueHKey key;
    if (::RegCreateKeyExW(HKEY_CURRENT_USER, key_path.c_str(), 0, nullptr, 0, KEY_SET_VALUE, nullptr, key.put(), nullptr) != ERROR_SUCCESS) {
        return;
    }
    ::RegSetValueExW(
        key.get(), value_name.c_str(), 0, REG_SZ,
        reinterpret_cast<const BYTE*>(data.c_str()),
        static_cast<DWORD>((data.size() + 1) * sizeof(wchar_t)));
}

void delete_reg_value(const std::wstring& key_path, const std::wstring& value_name) {
    UniqueHKey key;
    if (::RegOpenKeyExW(HKEY_CURRENT_USER, key_path.c_str(), 0, KEY_SET_VALUE, key.put()) == ERROR_SUCCESS) {
        ::RegDeleteValueW(key.get(), value_name.c_str());
    }
}

void delete_reg_tree(const std::wstring& key_path) {
    ::RegDeleteTreeW(HKEY_CURRENT_USER, key_path.c_str());
}

bool query_reg_sz(const std::wstring& key_path, const std::wstring& value_name, std::wstring& out) {
    DWORD bytes = 0;
    if (::RegGetValueW(
            HKEY_CURRENT_USER, key_path.c_str(), value_name.c_str(),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND,
            nullptr, nullptr, &bytes) != ERROR_SUCCESS) {
        return false;
    }
    if (bytes == 0) {
        out.clear();
        return true;
    }
    out.resize((bytes + sizeof(wchar_t) - 1) / sizeof(wchar_t), L'\0');
    DWORD buf_bytes = static_cast<DWORD>(out.size() * sizeof(wchar_t));
    if (::RegGetValueW(
            HKEY_CURRENT_USER, key_path.c_str(), value_name.c_str(),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND,
            nullptr, out.data(), &buf_bytes) != ERROR_SUCCESS) {
        return false;
    }
    out.resize(buf_bytes / sizeof(wchar_t));
    while (!out.empty() && out.back() == L'\0') out.pop_back();
    return true;
}

bool reg_value_exists(HKEY hive, const std::wstring& key_path, const std::wstring& value_name) {
    UniqueHKey key;
    if (::RegOpenKeyExW(hive, key_path.c_str(), 0, KEY_READ, key.put()) != ERROR_SUCCESS) {
        return false;
    }
    return ::RegQueryValueExW(key.get(), value_name.c_str(), nullptr, nullptr, nullptr, nullptr) == ERROR_SUCCESS;
}

bool reg_key_exists(HKEY hive, const std::wstring& key_path) {
    UniqueHKey key;
    return ::RegOpenKeyExW(hive, key_path.c_str(), 0, KEY_READ, key.put()) == ERROR_SUCCESS;
}

} // namespace

FileAssociationManager::FileAssociationManager(
    std::wstring classes_root,
    std::filesystem::path executable_path
)
    : classes_root_(std::move(classes_root)),
      exe_path_(executable_path.empty() ? get_current_exe_path() : std::move(executable_path)),
      manage_registered_apps_(classes_root_ == kDefaultClassesRoot) {}

std::wstring FileAssociationManager::prog_id_for_ext(std::wstring_view ext) const {
    std::wstring norm = normalize_ext(ext);
    if (norm.size() > 1) return prog_id_ + L"." + norm.substr(1);
    return prog_id_;
}

std::wstring FileAssociationManager::type_name_for_ext(std::wstring_view ext) {
    static const std::unordered_map<std::wstring, std::wstring> kNames = {
        {L".jpg", L"JPG Image"},
        {L".jpeg", L"JPEG Image"},
        {L".jfif", L"JFIF Image"},
        {L".png", L"PNG Image"},
        {L".webp", L"WebP Image"},
        {L".avif", L"AVIF Image"},
        {L".jxl", L"JPEG XL Image"},
        {L".svg", L"SVG Vector Image"},
        {L".bmp", L"BMP Image"},
        {L".tif", L"TIF Image"},
        {L".tiff", L"TIFF Image"},
        {L".gif", L"GIF Image"},
        {L".ico", L"ICO Icon"},
        {L".heic", L"HEIC Image"},
        {L".heif", L"HEIF Image"},
        {L".dng", L"DNG RAW Image"},
        {L".cr2", L"Canon CR2 RAW Image"},
        {L".cr3", L"Canon CR3 RAW Image"},
        {L".nef", L"Nikon NEF RAW Image"},
        {L".arw", L"Sony ARW RAW Image"},
        {L".raf", L"Fujifilm RAF RAW Image"},
        {L".orf", L"Olympus ORF RAW Image"},
        {L".rw2", L"Panasonic RW2 RAW Image"},
        {L".pef", L"Pentax PEF RAW Image"},
        {L".srw", L"Samsung SRW RAW Image"},
    };
    std::wstring norm = normalize_ext(ext);
    auto it = kNames.find(norm);
    if (it != kNames.end()) return it->second;
    std::wstring upper = norm.size() > 1 ? norm.substr(1) : L"IMAGE";
    for (wchar_t& c : upper) {
        if (c >= L'a' && c <= L'z') c = static_cast<wchar_t>(c - L'a' + L'A');
    }
    return upper + L" Image";
}

std::wstring FileAssociationManager::open_command() const {
    return L"\"" + exe_path_.wstring() + L"\" \"%1\"";
}

std::wstring FileAssociationManager::icon_location() const {
    if (exe_path_.empty()) return {};
    return exe_path_.wstring() + L",0";
}

std::pair<std::vector<std::wstring>, std::vector<std::wstring>> FileAssociationManager::apply_associations(
    const std::vector<std::wstring>& associated_extensions,
    const std::vector<std::wstring>& open_with_extensions
) {
    if (exe_path_.empty()) {
        return {{}, {}};
    }
    auto assoc_list = normalize_ext_list(associated_extensions);
    auto ow_list = normalize_ext_list(open_with_extensions);
    std::set<std::wstring> assoc_set(assoc_list.begin(), assoc_list.end());
    std::set<std::wstring> ow_set(ow_list.begin(), ow_list.end());

    const std::wstring cmd = open_command();
    const std::wstring icon = icon_location();

    // Clean legacy generic ProgId
    delete_reg_tree(classes_root_ + L"\\" + prog_id_);

    for (std::wstring_view ext_sv : kSupportedExtensions) {
        std::wstring ext(ext_sv);
        std::wstring ext_prog = prog_id_for_ext(ext);
        std::wstring type_name = type_name_for_ext(ext);
        std::wstring prog_root = classes_root_ + L"\\" + ext_prog;
        std::wstring ext_key = classes_root_ + L"\\" + ext;
        std::wstring owp_key = ext_key + L"\\OpenWithProgids";
        delete_reg_value(owp_key, prog_id_);

        if (assoc_set.contains(ext)) {
            set_reg_sz(prog_root, L"", type_name);
            set_reg_sz(prog_root, L"FriendlyTypeName", type_name);
            set_reg_sz(prog_root + L"\\Application", L"ApplicationName", L"Viewra");
            if (!icon.empty()) {
                set_reg_sz(prog_root + L"\\Application", L"ApplicationIcon", icon);
                set_reg_sz(prog_root + L"\\DefaultIcon", L"", icon);
            }
            set_reg_sz(prog_root + L"\\shell\\open", L"FriendlyAppName", L"Viewra");
            if (!icon.empty()) {
                set_reg_sz(prog_root + L"\\shell\\open", L"Icon", icon);
            }
            set_reg_sz(prog_root + L"\\shell\\open\\command", L"", cmd);

            set_reg_sz(ext_key, L"", ext_prog);
            set_reg_sz(owp_key, ext_prog, L"");
        } else {
            delete_reg_tree(prog_root);
            delete_reg_value(owp_key, ext_prog);
            std::wstring cur_val;
            if (query_reg_sz(ext_key, L"", cur_val) && (cur_val == prog_id_ || cur_val == ext_prog)) {
                delete_reg_value(ext_key, L"");
            }
        }
    }

    if (manage_registered_apps_) {
        if (!assoc_list.empty()) {
            std::wstring cap(kCapabilitiesPath);
            set_reg_sz(cap, L"ApplicationName", L"Viewra");
            set_reg_sz(cap, L"ApplicationDescription", L"Ultra-lightweight native image viewer.");
            if (!icon.empty()) {
                set_reg_sz(cap, L"ApplicationIcon", icon);
            }
            std::wstring fa_path = cap + L"\\FileAssociations";
            delete_reg_tree(fa_path);
            for (const auto& ext : assoc_list) {
                set_reg_sz(fa_path, ext, prog_id_for_ext(ext));
            }
            set_reg_sz(std::wstring(kRegisteredAppsPath), L"Viewra", cap);
        } else {
            delete_reg_value(std::wstring(kRegisteredAppsPath), L"Viewra");
            delete_reg_tree(std::wstring(kCapabilitiesPath));
        }
    }

    // Explorer "Open with >"
    std::wstring app_root = classes_root_ + L"\\Applications\\" + app_key_name_;
    if (!ow_list.empty()) {
        set_reg_sz(app_root, L"FriendlyAppName", L"Viewra");
        set_reg_sz(app_root + L"\\Application", L"ApplicationName", L"Viewra");
        if (!icon.empty()) {
            set_reg_sz(app_root + L"\\Application", L"ApplicationIcon", icon);
            set_reg_sz(app_root + L"\\DefaultIcon", L"", icon);
        }
        set_reg_sz(app_root + L"\\shell\\open", L"FriendlyAppName", L"Viewra");
        if (!icon.empty()) {
            set_reg_sz(app_root + L"\\shell\\open", L"Icon", icon);
        }
        set_reg_sz(app_root + L"\\shell\\open\\command", L"", cmd);
        std::wstring st_key = app_root + L"\\SupportedTypes";
        delete_reg_tree(st_key);
        for (const auto& ext : ow_list) {
            set_reg_sz(st_key, ext, L"");
        }
    } else {
        delete_reg_tree(app_root);
    }

    for (std::wstring_view ext_sv : kSupportedExtensions) {
        std::wstring ext(ext_sv);
        std::wstring owl = classes_root_ + L"\\" + ext + L"\\OpenWithList\\" + app_key_name_;
        delete_reg_tree(classes_root_ + L"\\SystemFileAssociations\\" + ext + L"\\shell\\OpenWithViewra");
        if (ow_set.contains(ext)) {
            set_reg_sz(owl, L"", L"");
        } else {
            delete_reg_tree(owl);
        }
    }

    if (manage_registered_apps_) {
        ::SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, nullptr, nullptr);
    }
    return {assoc_list, ow_list};
}

std::pair<std::set<std::wstring>, std::set<std::wstring>> FileAssociationManager::get_integration_state() const {
    std::set<std::wstring> associated;
    std::set<std::wstring> open_with;

    // Also inspect HKLM when using default Classes root so All-Users Inno Setup installs show up accurately
    const bool check_hklm = manage_registered_apps_;

    for (std::wstring_view ext_sv : kSupportedExtensions) {
        std::wstring ext(ext_sv);
        std::wstring owp_key = classes_root_ + L"\\" + ext + L"\\OpenWithProgids";
        const std::wstring ext_pid = prog_id_for_ext(ext);
        if (reg_value_exists(HKEY_CURRENT_USER, owp_key, ext_pid) ||
            reg_value_exists(HKEY_CURRENT_USER, owp_key, prog_id_) ||
            (check_hklm && (reg_value_exists(HKEY_LOCAL_MACHINE, owp_key, ext_pid) ||
                            reg_value_exists(HKEY_LOCAL_MACHINE, owp_key, prog_id_)))) {
            associated.insert(ext);
        }
        std::wstring owl_key = classes_root_ + L"\\" + ext + L"\\OpenWithList\\" + app_key_name_;
        if (reg_key_exists(HKEY_CURRENT_USER, owl_key) ||
            (check_hklm && reg_key_exists(HKEY_LOCAL_MACHINE, owl_key))) {
            open_with.insert(ext);
        }
    }

    auto scan_supported_types = [&](HKEY hive) {
        std::wstring st_key = classes_root_ + L"\\Applications\\" + app_key_name_ + L"\\SupportedTypes";
        UniqueHKey key;
        if (::RegOpenKeyExW(hive, st_key.c_str(), 0, KEY_READ, key.put()) == ERROR_SUCCESS) {
            DWORD idx = 0;
            wchar_t name_buf[256]{};
            for (;;) {
                DWORD name_len = 256;
                if (::RegEnumValueW(key.get(), idx++, name_buf, &name_len, nullptr, nullptr, nullptr, nullptr) != ERROR_SUCCESS) {
                    break;
                }
                std::wstring ext = normalize_ext(std::wstring_view(name_buf, name_len));
                if (is_supported_extension(ext)) {
                    open_with.insert(ext);
                }
            }
        }
    };
    scan_supported_types(HKEY_CURRENT_USER);
    if (check_hklm) scan_supported_types(HKEY_LOCAL_MACHINE);

    return {associated, open_with};
}

std::vector<std::wstring> FileAssociationManager::get_extensions_overridden_by_user_choice(
    const std::vector<std::wstring>& extensions
) const {
    if (!manage_registered_apps_) return {};
    std::vector<std::wstring> overridden;
    for (const auto& ext : normalize_ext_list(extensions)) {
        std::wstring pid;
        // Windows 11 24H2+ uses UserChoiceLatest\ProgId before legacy UserChoice
        std::wstring ucl_key = std::wstring(kExplorerFileExtsPath) + L"\\" + ext + L"\\UserChoiceLatest\\ProgId";
        if (!query_reg_sz(ucl_key, L"ProgId", pid) || pid.empty()) {
            std::wstring uc_key = std::wstring(kExplorerFileExtsPath) + L"\\" + ext + L"\\UserChoice";
            if (!query_reg_sz(uc_key, L"ProgId", pid)) {
                if (!query_reg_sz(uc_key, L"Progid", pid)) continue;
            }
        }
        const std::wstring ext_pid = prog_id_for_ext(ext);
        if (!pid.empty() &&
            ::_wcsicmp(pid.c_str(), prog_id_.c_str()) != 0 &&
            ::_wcsicmp(pid.c_str(), ext_pid.c_str()) != 0) {
            overridden.push_back(ext);
        }
    }
    return overridden;
}

bool FileAssociationManager::open_windows_default_apps() {
    auto res = reinterpret_cast<INT_PTR>(
        ::ShellExecuteW(nullptr, L"open", L"ms-settings:defaultapps", nullptr, nullptr, SW_SHOWNORMAL));
    return res > 32;
}

} // namespace viewra::win32
