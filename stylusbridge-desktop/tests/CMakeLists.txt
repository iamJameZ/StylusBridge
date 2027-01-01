find_package(Qt${QT_MAJOR} COMPONENTS Test REQUIRED)

add_executable(test_packetdecoder test_packetdecoder.cpp ../packetdecoder.cpp)
# Links the real VirtualStylus against a fake uinput that records events, so
# no virtual device is created on the machine running the tests.
add_executable(test_virtualstylus test_virtualstylus.cpp
    ../virtualstylus.cpp ../virtualstylus.h
    ../pressuretranslator.cpp ../displayscreentranslator.cpp)

add_executable(test_wificlient test_wificlient.cpp
    ../wificlient.cpp ../wificlient.h ../packetdecoder.cpp)

add_executable(test_pressurecurve test_pressurecurve.cpp ../pressuretranslator.cpp)

add_executable(test_golden test_golden.cpp
    ../wificlient.cpp ../wificlient.h ../packetdecoder.cpp ../pressuretranslator.cpp)
target_compile_definitions(test_golden PRIVATE
    GOLDEN_FIXTURE_DIR="${PROJECT_SOURCE_DIR}/../stylusbridge-core/tests/fixtures")

add_executable(test_canvasipc test_canvasipc.cpp ../canvasipc.cpp ../canvasipc.h
    ../canvaslauncher.cpp ../canvaslauncher.h)
target_compile_definitions(test_canvasipc PRIVATE ENABLE_NATIVE_CANVAS)

if(USE_RUST_CORE AND USE_RUST_WIFI)
    target_compile_definitions(test_wificlient PRIVATE USE_RUST_WIFI)
    target_link_libraries(test_wificlient PRIVATE "${RUST_CORE_A}" pthread dl m)
    add_dependencies(test_wificlient rust_core)
endif()

foreach(name test_pressurecurve test_packetdecoder test_virtualstylus test_wificlient test_golden test_canvasipc)
    target_include_directories(${name} PRIVATE ${PROJECT_SOURCE_DIR})
    target_link_libraries(${name} PRIVATE ${QT_LIBS} Qt${QT_MAJOR}::Test)
    add_test(NAME ${name} COMMAND ${name})
    set_tests_properties(${name} PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen")
endforeach()
