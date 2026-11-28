#pragma once

#include <filesystem>
#include <set>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace viewra::win32 {

inline constexpr std::wstring_view kDefaultClassesRoot = L"Software\\Classes";
inline constexpr std::wstring_view kCapabilitiesPath = L"Software\\Viewra\\Capabilities";
inline constexpr std::wstring_view kRegisteredAppsPath = L"Software\\RegisteredApplications";
inline constexpr std::wstring_view kExplorerFileExtsPath = L"Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts";

class FileAssociationManager {
public:
    explicit FileAssociationManager(
        std::wstring classes_root = std::wstring(kDefaultClassesRoot),
        std::filesystem::path executable_path = {}
    );

    [[nodiscard]] std::wstring prog_id_for_ext(std::wstring_view ext) const;
    [[nodiscard]] static std::wstring type_name_for_ext(std::wstring_view ext);
    [[nodiscard]] std::wstring open_command() const;

    // Sync exact File Association and Explorer "Open with" sets to HKCU (no admin rights required).
    std::pair<std::vector<std::wstring>, std::vector<std::wstring>> apply_associations(
        const std::vector<std::wstring>& associated_extensions,
        const std::vector<std::wstring>& open_with_extensions
    );

    [[nodiscard]] std::pair<std::set<std::wstring>, std::set<std::wstring>> get_integration_state() const;
    [[nodiscard]] std::vector<std::wstring> get_extensions_overridden_by_user_choice(
        const std::vector<std::wstring>& extensions
    ) const;

    static bool open_windows_default_apps();

private:
    std::wstring icon_location() const;

    std::wstring classes_root_;
    std::wstring prog_id_ = L"Viewra.Image";
    std::wstring app_key_name_ = L"Viewra.exe";
    std::filesystem::path exe_path_;
    bool manage_registered_apps_ = true;
};

} // namespace viewra::win32
