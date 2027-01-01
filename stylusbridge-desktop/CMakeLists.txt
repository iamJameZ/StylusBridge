cmake_minimum_required(VERSION 3.16)

# Project Definition
project(StylusBridge VERSION 0.1.0 LANGUAGES CXX C)

option(USE_RUST_CORE "Use the Rust stylusbridge-core input hot path" ON)
option(USE_RUST_WIFI "Use the Rust Wi-Fi transport (requires USE_RUST_CORE)" ON)
option(ENABLE_NATIVE_CANVAS "Build and install the native excalidraw-rs companion canvas" OFF)

# -----------------------------------------------------------------------------
# 1. Project Configuration & C++20 Standard
# -----------------------------------------------------------------------------
set(CMAKE_AUTOUIC ON)
set(CMAKE_AUTOMOC ON)
set(CMAKE_AUTORCC ON)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

# -----------------------------------------------------------------------------
# 2. Dependencies (Qt Quick + LibUSB + Network)
# -----------------------------------------------------------------------------
# Main.qml uses QtGraphicalEffects, which was removed in Qt 6, so a Qt 6 build
# compiles but cannot load its UI. Stay on Qt 5 until the QML is ported.
set(QT_MAJOR 5)
find_package(Qt5 COMPONENTS Quick Qml Core Gui Svg Widgets Network Bluetooth REQUIRED)
set(QT_LIBS Qt5::Quick Qt5::Qml Qt5::Core Qt5::Gui Qt5::Svg Qt5::Widgets Qt5::Network Qt5::Bluetooth)

find_package(PkgConfig REQUIRED)
pkg_check_modules(LIBUSB REQUIRED libusb-1.0)

# -----------------------------------------------------------------------------
# 3. Source Definitions
# -----------------------------------------------------------------------------
set(PROJECT_SOURCES
    # Core Application
    main.cpp
    
    # QML Bridge & Logic (Phase 5)
    backend.cpp
    backend.h
    
    # NEW: Networking (Phase 6)
    wificlient.cpp
    wificlient.h
    bluetoothserver.cpp
    bluetoothserver.h
    protocol.h

    # Native canvas companion IPC and launcher
    canvasipc.cpp
    canvasipc.h
    canvaslauncher.cpp
    canvaslauncher.h

    # Logic (Preserved from Phase 3/4)
    accessory.cpp
    accessory.h
    packetdecoder.cpp
    packetdecoder.h
    debugflag.h
    linux-adk.cpp
    linux-adk.h
    virtualstylus.cpp
    virtualstylus.h
    displayscreentranslator.cpp
    displayscreentranslator.h
    pressuretranslator.cpp
    pressuretranslator.h
    filepermissionvalidator.cpp
    filepermissionvalidator.h
    
    # Resources
    assets.qrc
    Main.qml  # Included here so it shows up in IDEs
    
    # Legacy C Sources (Required for uinput injection)
    error.c
    error.h
    uinput.c
    uinput.h
    log.c
    log.h
)

add_executable(StylusBridge ${PROJECT_SOURCES})

# -----------------------------------------------------------------------------
# 4. Rust core (optional, built from ../stylusbridge-core)
# -----------------------------------------------------------------------------
if(USE_RUST_CORE)
    find_program(CARGO_EXECUTABLE cargo REQUIRED)
    set(RUST_CORE_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../stylusbridge-core")
    set(RUST_CORE_A "${CMAKE_CURRENT_BINARY_DIR}/libstylusbridge_core.a")

    file(GLOB_RECURSE RUST_CORE_SOURCES
        "${RUST_CORE_DIR}/Cargo.toml"
        "${RUST_CORE_DIR}/src/*.rs"
    )

    add_custom_command(
        OUTPUT "${RUST_CORE_A}"
        COMMAND ${CMAKE_COMMAND} -E env "CARGO_TARGET_DIR=${CMAKE_CURRENT_BINARY_DIR}/rust-target"
                "${CARGO_EXECUTABLE}" build --release
                --manifest-path "${RUST_CORE_DIR}/Cargo.toml"
        COMMAND ${CMAKE_COMMAND} -E copy_if_different
                "${CMAKE_CURRENT_BINARY_DIR}/rust-target/release/libstylusbridge_core.a"
                "${RUST_CORE_A}"
        DEPENDS ${RUST_CORE_SOURCES}
        WORKING_DIRECTORY "${RUST_CORE_DIR}"
        COMMENT "Building Rust stylusbridge-core"
        VERBATIM
    )
    add_custom_target(rust_core DEPENDS "${RUST_CORE_A}")
    add_dependencies(StylusBridge rust_core)
    target_compile_definitions(StylusBridge PRIVATE USE_RUST_CORE)
    if(USE_RUST_WIFI)
        target_compile_definitions(StylusBridge PRIVATE USE_RUST_WIFI)
    endif()
    target_link_libraries(StylusBridge PRIVATE "${RUST_CORE_A}" pthread dl m)
endif()

# -----------------------------------------------------------------------------
# 4b. Native canvas companion (optional, built from the pinned fork)
# -----------------------------------------------------------------------------
if(ENABLE_NATIVE_CANVAS)
    find_program(CARGO_EXECUTABLE cargo REQUIRED)
    include(ExternalProject)
    set(EXCALIDRAW_RS_SOURCE_DIR "${CMAKE_CURRENT_SOURCE_DIR}/third_party/excalidraw-rs")
    set(EXCALIDRAW_RS_TARGET_DIR "${CMAKE_CURRENT_BINARY_DIR}/excalidraw-rs-target")
    set(EXCALIDRAW_RS_BINARY "${CMAKE_CURRENT_BINARY_DIR}/excalidraw-rs")

    ExternalProject_Add(excalidraw_rs_companion
        SOURCE_DIR "${EXCALIDRAW_RS_SOURCE_DIR}"
        CONFIGURE_COMMAND ""
        BUILD_COMMAND ${CMAKE_COMMAND} -E env "CARGO_TARGET_DIR=${EXCALIDRAW_RS_TARGET_DIR}"
            "${CARGO_EXECUTABLE}" build --release
            --manifest-path "${EXCALIDRAW_RS_SOURCE_DIR}/Cargo.toml"
        BUILD_BYPRODUCTS "${EXCALIDRAW_RS_TARGET_DIR}/release/excalidraw-rs"
        BUILD_IN_SOURCE FALSE
        BUILD_ALWAYS TRUE
        INSTALL_COMMAND ${CMAKE_COMMAND} -E copy
            "${EXCALIDRAW_RS_TARGET_DIR}/release/excalidraw-rs" "${EXCALIDRAW_RS_BINARY}"
        INSTALL_BYPRODUCTS "${EXCALIDRAW_RS_BINARY}"
    )
    # Always let cargo decide whether source files changed; the ExternalProject
    # stamp alone would miss edits to the vendored fork.
    add_dependencies(StylusBridge excalidraw_rs_companion)
    target_compile_definitions(StylusBridge PRIVATE ENABLE_NATIVE_CANVAS)
    install(PROGRAMS "${EXCALIDRAW_RS_BINARY}" DESTINATION libexec/stylusbridge)
    install(FILES "${EXCALIDRAW_RS_SOURCE_DIR}/LICENSE"
        DESTINATION share/doc/stylusbridge/licenses
        RENAME excalidraw-rs-LICENSE)
    install(DIRECTORY "${EXCALIDRAW_RS_SOURCE_DIR}/licenses/"
        DESTINATION share/doc/stylusbridge/licenses/excalidraw-rs)
endif()

# -----------------------------------------------------------------------------
# 5. Linkage & Include Directories
# -----------------------------------------------------------------------------
target_include_directories(StylusBridge PRIVATE
    ${LIBUSB_INCLUDE_DIRS}
    ${CMAKE_CURRENT_SOURCE_DIR}
)

target_compile_definitions(StylusBridge PRIVATE INKBRIDGE_VERSION="${PROJECT_VERSION}")

target_link_libraries(StylusBridge PRIVATE
    ${QT_LIBS}
    ${LIBUSB_LIBRARIES}
)

if(LIBUSB_LDFLAGS)
    target_link_options(StylusBridge PRIVATE ${LIBUSB_LDFLAGS})
endif()

# -----------------------------------------------------------------------------
# 5. Compiler Warnings
# -----------------------------------------------------------------------------
if(MSVC)
    target_compile_options(StylusBridge PRIVATE /W4)
else()
    target_compile_options(StylusBridge PRIVATE -Wall -Wextra -Wpedantic)
endif()

# -----------------------------------------------------------------------------
# 6. Installation & Deployment
# -----------------------------------------------------------------------------
# Tests: cmake -DBUILD_TESTING=ON, then ctest
include(CTest)
if(BUILD_TESTING)
    add_subdirectory(tests)
endif()

include(GNUInstallDirs)

install(TARGETS StylusBridge
    RUNTIME DESTINATION ${CMAKE_INSTALL_BINDIR}
    BUNDLE DESTINATION .
)

# Standard Linux Desktop integrations
install(FILES assets/stylusbridge.desktop DESTINATION ${CMAKE_INSTALL_DATADIR}/applications)
install(FILES assets/stylusbridge.png DESTINATION ${CMAKE_INSTALL_DATADIR}/icons/hicolor/512x512/apps)
# udev only reads fixed locations, so this deliberately ignores the prefix's
# library directory (which may be lib64 or lib/x86_64-linux-gnu).
set(UDEV_RULES_DIR "lib/udev/rules.d" CACHE STRING "Where to install the udev rules")
install(FILES assets/70-stylusbridge.rules DESTINATION ${UDEV_RULES_DIR})

# Run as root by the "Fix it" button. The policy names this exact path, and
# polkit only reads /usr/share, so both assume the /usr prefix.
install(PROGRAMS packaging/wifi-fix DESTINATION lib/stylusbridge)
install(FILES packaging/com.github.iamjamez.stylusbridge.policy DESTINATION share/polkit-1/actions)

# Packages: cpack -G DEB, or cpack -G RPM
set(CPACK_PACKAGE_NAME "stylusbridge")
set(CPACK_PACKAGE_CONTACT "StylusBridge contributors")
set(CPACK_PACKAGE_DESCRIPTION_SUMMARY "Use an Android device as a graphics tablet")
set(CPACK_PACKAGE_HOMEPAGE_URL "https://github.com/iamJameZ/StylusBridge")
set(CPACK_PACKAGING_INSTALL_PREFIX "/usr")
set(CPACK_STRIP_FILES ON)

# Shared libraries are detected; QML modules are loaded at run time, so list them.
set(CPACK_DEBIAN_FILE_NAME DEB-DEFAULT)
set(CPACK_DEBIAN_PACKAGE_SHLIBDEPS ON)
set(CPACK_DEBIAN_PACKAGE_DEPENDS "qml-module-qtquick2, qml-module-qtquick-window2, qml-module-qtquick-controls2, qml-module-qtquick-templates2, qml-module-qtquick-layouts, qml-module-qtgraphicaleffects, libqt5svg5")
set(CPACK_DEBIAN_PACKAGE_RECOMMENDS "bluez, pkexec")
set(CPACK_DEBIAN_PACKAGE_SECTION "graphics")
set(CPACK_DEBIAN_PACKAGE_CONTROL_EXTRA
    "${CMAKE_CURRENT_SOURCE_DIR}/packaging/postinst;${CMAKE_CURRENT_SOURCE_DIR}/packaging/prerm")

set(CPACK_RPM_FILE_NAME RPM-DEFAULT)
if(ENABLE_NATIVE_CANVAS)
    set(CPACK_RPM_PACKAGE_LICENSE "AGPL-3.0-or-later AND MIT")
else()
    set(CPACK_RPM_PACKAGE_LICENSE "AGPL-3.0-or-later")
endif()
set(CPACK_RPM_PACKAGE_REQUIRES "qt5-qtquickcontrols2, qt5-qtgraphicaleffects, qt5-qtsvg")
set(CPACK_RPM_POST_INSTALL_SCRIPT_FILE "${CMAKE_CURRENT_SOURCE_DIR}/packaging/postinst")
set(CPACK_RPM_PRE_UNINSTALL_SCRIPT_FILE "${CMAKE_CURRENT_SOURCE_DIR}/packaging/prerm")
set(CPACK_RPM_EXCLUDE_FROM_AUTO_FILELIST_ADDITION
    /usr/share/applications /usr/share/icons /usr/share/icons/hicolor
    /usr/share/icons/hicolor/512x512 /usr/share/icons/hicolor/512x512/apps
    /usr/lib/udev /usr/lib/udev/rules.d
    /usr/share/polkit-1 /usr/share/polkit-1/actions)
include(CPack)

add_custom_command(TARGET StylusBridge POST_BUILD
    COMMAND ${CMAKE_COMMAND} -E copy_if_different
    ${CMAKE_CURRENT_SOURCE_DIR}/Main.qml
    $<TARGET_FILE_DIR:StylusBridge>)


#    =============================================================================
# LINUX SYSTEM & Bluetooth NOTE
# =============================================================================
# Qt Bluetooth on Linux uses BlueZ under the hood. Make sure it's installed:
#
#   sudo apt install libbluetooth-dev bluetooth bluez
#
# The desktop machine's Bluetooth adapter must also be:
#   1. Enabled:       sudo systemctl start bluetooth
#   2. Powered on:    bluetoothctl power on
#   3. Paired with the Android device before first use
#      (pairing only needs to happen once)