cmake_minimum_required(VERSION 3.25)
project(Viewra VERSION 1.0.0 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

# Ensure Windows 10 1903+ / Windows 11 APIs and Unicode everywhere
add_compile_definitions(
    UNICODE
    _UNICODE
    NOMINMAX
    WIN32_LEAN_AND_MEAN
    _WIN32_WINNT=0x0A00
    NTDDI_VERSION=0x0A000007
)

if(MSVC)
    add_compile_options(/W4 /permissive- /utf-8 /EHsc /Zc:__cplusplus)
    # Suppress harmless Win32/COM warnings if any, keep real warnings sharp
    add_compile_options(/wd4100)
endif()

find_package(libheif CONFIG REQUIRED)
find_package(WebP CONFIG REQUIRED)
find_package(lunasvg CONFIG REQUIRED)
find_package(lcms2 CONFIG REQUIRED)
find_package(libjpeg-turbo CONFIG REQUIRED)
find_package(libraw CONFIG REQUIRED)
find_package(mimalloc CONFIG REQUIRED)
find_package(GTest CONFIG REQUIRED)

find_library(JXL_LIB NAMES jxl REQUIRED)
find_library(JXL_THREADS_LIB NAMES jxl_threads REQUIRED)
find_library(JXL_CMS_LIB NAMES jxl_cms REQUIRED)

# ---------------------------------------------------------------------------
# 1. viewra_core (Headless image codecs, EXIF, image ops, camera, cache)
# ---------------------------------------------------------------------------
file(GLOB VIEWRA_CORE_SOURCES CONFIGURE_DEPENDS
    "${CMAKE_CURRENT_SOURCE_DIR}/src/core/*.cpp"
    "${CMAKE_CURRENT_SOURCE_DIR}/src/core/*.hpp"
)
add_library(viewra_core STATIC ${VIEWRA_CORE_SOURCES})
target_include_directories(viewra_core PUBLIC "${CMAKE_CURRENT_SOURCE_DIR}/src")
target_link_libraries(viewra_core PUBLIC
    heif
    WebP::webp
    WebP::webpdemux
    WebP::libwebpmux
    lunasvg::lunasvg
    lcms2::lcms2
    $<IF:$<TARGET_EXISTS:libjpeg-turbo::turbojpeg>,libjpeg-turbo::turbojpeg,libjpeg-turbo::turbojpeg-static>
    libraw::raw_r
    ${JXL_LIB}
    ${JXL_THREADS_LIB}
    ${JXL_CMS_LIB}
    windowscodecs
    ole32
    shlwapi
)

# ---------------------------------------------------------------------------
# 2. viewra_win32 (Settings, HKCU File Assoc, IPC, Shell Ops, DWM Theme)
# ---------------------------------------------------------------------------
file(GLOB VIEWRA_WIN32_SOURCES CONFIGURE_DEPENDS
    "${CMAKE_CURRENT_SOURCE_DIR}/src/win32/*.cpp"
    "${CMAKE_CURRENT_SOURCE_DIR}/src/win32/*.hpp"
)
add_library(viewra_win32 STATIC ${VIEWRA_WIN32_SOURCES})
target_include_directories(viewra_win32 PUBLIC "${CMAKE_CURRENT_SOURCE_DIR}/src")
target_link_libraries(viewra_win32 PUBLIC
    viewra_core
    advapi32
    shell32
    shlwapi
    dwmapi
    ole32
    uuid
    user32
    gdi32
)

# ---------------------------------------------------------------------------
# 3. viewra_ui (D3D11/Direct2D 1.3 Fluent 2 UI, Canvas, Panels, Dialogs)
# ---------------------------------------------------------------------------
file(GLOB VIEWRA_UI_SOURCES CONFIGURE_DEPENDS
    "${CMAKE_CURRENT_SOURCE_DIR}/src/ui/*.cpp"
    "${CMAKE_CURRENT_SOURCE_DIR}/src/ui/*.hpp"
)
add_library(viewra_ui STATIC ${VIEWRA_UI_SOURCES})
target_include_directories(viewra_ui PUBLIC "${CMAKE_CURRENT_SOURCE_DIR}/src")
target_link_libraries(viewra_ui PUBLIC
    viewra_core
    viewra_win32
    d3d11
    dxgi
    d2d1
    dwrite
    dwmapi
    uxtheme
    user32
    gdi32
    shell32
)

# ---------------------------------------------------------------------------
# 4. Viewra.exe (Windows GUI subsystem + delay-loaded heif.dll)
# ---------------------------------------------------------------------------
file(GLOB VIEWRA_APP_SOURCES CONFIGURE_DEPENDS
    "${CMAKE_CURRENT_SOURCE_DIR}/src/app/*.cpp"
    "${CMAKE_CURRENT_SOURCE_DIR}/src/app/*.hpp"
)
add_executable(Viewra WIN32
    ${VIEWRA_APP_SOURCES}
    "${CMAKE_CURRENT_SOURCE_DIR}/assets/viewra.rc"
)
target_link_libraries(Viewra PRIVATE
    viewra_ui
    viewra_win32
    viewra_core
    $<IF:$<TARGET_EXISTS:mimalloc-static>,mimalloc-static,mimalloc>
    delayimp
)
if(MSVC)
    target_link_options(Viewra PRIVATE
        /DELAYLOAD:heif.dll
        /DELAYLOAD:jxl.dll
        /DELAYLOAD:jxl_threads.dll
        /DELAYLOAD:raw_r.dll
        /MANIFEST:NO
    )
endif()

# Copy delay-loaded and codec runtime DLLs next to Viewra.exe (applocal only sees eager imports)
set(VCPKG_BIN_DIR "${CMAKE_BINARY_DIR}/vcpkg_installed/${VCPKG_TARGET_TRIPLET}/$<IF:$<CONFIG:Debug>,debug/bin,bin>")

# ---------------------------------------------------------------------------
# 5. GoogleTest suite (viewra_tests)
# ---------------------------------------------------------------------------
enable_testing()
file(GLOB VIEWRA_TEST_SOURCES CONFIGURE_DEPENDS
    "${CMAKE_CURRENT_SOURCE_DIR}/tests/*.cpp"
)
add_executable(viewra_tests ${VIEWRA_TEST_SOURCES})
target_link_libraries(viewra_tests PRIVATE
    viewra_ui
    viewra_win32
    viewra_core
    $<IF:$<TARGET_EXISTS:mimalloc-static>,mimalloc-static,mimalloc>
    GTest::gtest_main
    delayimp
)
if(MSVC)
    target_link_options(viewra_tests PRIVATE
        /DELAYLOAD:heif.dll
        /DELAYLOAD:jxl.dll
        /DELAYLOAD:jxl_threads.dll
        /DELAYLOAD:raw_r.dll
    )
endif()

foreach(_dll
    heif.dll libde265.dll dav1d.dll
    libwebp.dll libwebpdemux.dll libwebpmux.dll libsharpyuv.dll
    lunasvg.dll plutovg.dll
    lcms2-2.dll
    turbojpeg.dll spng.dll
    jxl.dll jxl_cms.dll jxl_threads.dll brotlicommon.dll brotlidec.dll brotlienc.dll hwy.dll
    raw_r.dll libz.dll
    mimalloc.dll mimalloc-redirect.dll
)
    add_custom_command(TARGET Viewra POST_BUILD
        COMMAND ${CMAKE_COMMAND} -E copy_if_different
            "${VCPKG_BIN_DIR}/${_dll}"
            "$<TARGET_FILE_DIR:Viewra>/${_dll}"
    )
    add_custom_command(TARGET viewra_tests POST_BUILD
        COMMAND ${CMAKE_COMMAND} -E copy_if_different
            "${VCPKG_BIN_DIR}/${_dll}"
            "$<TARGET_FILE_DIR:viewra_tests>/${_dll}"
    )
endforeach()

include(GoogleTest)
gtest_discover_tests(viewra_tests)
