cmake_minimum_required(VERSION 3.24)
project(auto_poke_runtime VERSION 0.1.0 LANGUAGES CXX)
set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
if(NOT WIN32)
  message(FATAL_ERROR "The device runtime currently targets Windows x64.")
endif()
find_package(OpenCV 4.12 REQUIRED COMPONENTS core imgproc imgcodecs videoio)
set(DEPS "${CMAKE_CURRENT_SOURCE_DIR}/../.deps")
function(download_header name url hash)
  if(NOT EXISTS "${DEPS}/${name}")
    file(DOWNLOAD "${url}" "${DEPS}/${name}" EXPECTED_HASH "SHA256=${hash}" TLS_VERIFY ON)
  endif()
  file(SHA256 "${DEPS}/${name}" actual)
  if(NOT actual STREQUAL hash)
    message(FATAL_ERROR "Dependency checksum mismatch: ${name}")
  endif()
endfunction()
download_header(json.hpp https://raw.githubusercontent.com/nlohmann/json/v3.12.0/single_include/nlohmann/json.hpp aaf127c04cb31c406e5b04a63f1ae89369fccde6d8fa7cdda1ed4f32dfc5de63)
download_header(httplib.h https://raw.githubusercontent.com/yhirose/cpp-httplib/v0.20.1/httplib.h 7d3f813d05dad23b9c66eb6d9c1ff3d66f6acfaf6e5900ce960f7990e78079ea)
set(POKEFINDER "${CMAKE_CURRENT_SOURCE_DIR}/../third_party/PokeFinder")
find_program(NODE_EXECUTABLE node REQUIRED)
execute_process(COMMAND "${NODE_EXECUTABLE}" "${CMAKE_CURRENT_SOURCE_DIR}/../tools/generate-bdsp-data.mjs" COMMAND_ERROR_IS_FATAL ANY)
execute_process(COMMAND "${NODE_EXECUTABLE}" "${CMAKE_CURRENT_SOURCE_DIR}/../tools/check-frlg-native-data.mjs" COMMAND_ERROR_IS_FATAL ANY)
execute_process(COMMAND "${NODE_EXECUTABLE}" "${CMAKE_CURRENT_SOURCE_DIR}/../tools/vendor-clipper.mjs" --check WORKING_DIRECTORY "${CMAKE_CURRENT_SOURCE_DIR}/.." COMMAND_ERROR_IS_FATAL ANY)
execute_process(COMMAND "${NODE_EXECUTABLE}" "${CMAKE_CURRENT_SOURCE_DIR}/../tools/vendor-rapidocr-reference.mjs" --check WORKING_DIRECTORY "${CMAKE_CURRENT_SOURCE_DIR}/.." COMMAND_ERROR_IS_FATAL ANY)
execute_process(COMMAND "${NODE_EXECUTABLE}" "${CMAKE_CURRENT_SOURCE_DIR}/../tools/verify-frlg-generator-resources.cjs" WORKING_DIRECTORY "${CMAKE_CURRENT_SOURCE_DIR}/.." COMMAND_ERROR_IS_FATAL ANY)
set(ORT_ROOT "${DEPS}/onnxruntime-win-x64-1.30.0")
if(NOT EXISTS "${ORT_ROOT}/include/onnxruntime_cxx_api.h")
  message(FATAL_ERROR "ONNX Runtime 1.30.0 SDK is missing; run npm run build:runtime to install the official verified SDK.")
endif()
file(SHA256 "${ORT_ROOT}/lib/onnxruntime.dll" ORT_DLL_HASH)
if(NOT ORT_DLL_HASH STREQUAL "7e39e2bdbba836d98071ef28620735ba36a47c554cf794585269aecc50fab0da")
  message(FATAL_ERROR "ONNX Runtime DLL checksum mismatch")
endif()
add_library(onnxruntime SHARED IMPORTED)
set_target_properties(onnxruntime PROPERTIES IMPORTED_IMPLIB "${ORT_ROOT}/lib/onnxruntime.lib" IMPORTED_LOCATION "${ORT_ROOT}/lib/onnxruntime.dll" INTERFACE_INCLUDE_DIRECTORIES "${ORT_ROOT}/include")
add_library(clipper STATIC "${CMAKE_CURRENT_SOURCE_DIR}/../third_party/clipper/src/clipper.cpp")
target_include_directories(clipper PUBLIC "${CMAKE_CURRENT_SOURCE_DIR}/../third_party/clipper/src")
if(MSVC)
  # Upstream's diagram comments contain original Windows-1252 bytes.
  target_compile_options(clipper PRIVATE /source-charset:.1252 /execution-charset:utf-8 /EHsc)
endif()
add_library(pokefinder_bdsp STATIC
  "${POKEFINDER}/Core/Gen8/Generators/StaticGenerator8.cpp"
  "${POKEFINDER}/Core/Gen8/Generators/IDGenerator8.cpp"
  "${POKEFINDER}/Core/Parents/Filters/IDFilter.cpp"
  "${POKEFINDER}/Core/Gen8/Profile8.cpp"
  "${POKEFINDER}/Core/Parents/Profile.cpp"
  "${POKEFINDER}/Core/Parents/States/State.cpp"
  "${POKEFINDER}/Core/Parents/Filters/StateFilter.cpp"
  "${POKEFINDER}/Core/RNG/Xorshift.cpp"
  "${POKEFINDER}/Core/RNG/Xoroshiro.cpp"
  "${POKEFINDER}/Core/RNG/LCRNG.cpp"
  "${POKEFINDER}/Core/RNG/LCRNGReverse.cpp"
  "${POKEFINDER}/Core/Util/Nature.cpp"
  "${POKEFINDER}/Core/Util/IVChecker.cpp"
  src/bdsp_personal_loader.cpp)
target_include_directories(pokefinder_bdsp PUBLIC "${POKEFINDER}" PRIVATE generated)
set_target_properties(pokefinder_bdsp PROPERTIES CXX_STANDARD 23)
if(MSVC)
  target_compile_options(pokefinder_bdsp PRIVATE /utf-8 /EHsc)
endif()
if(NOT EXISTS "${DEPS}/boost_1_90_0/boost/multiprecision/cpp_int.hpp")
  message(FATAL_ERROR "Boost 1.90.0 headers are missing; run npm run build:runtime to install the verified official archive.")
endif()
add_library(ecs_core STATIC src/ecs_text.cpp src/ecs_ast.cpp src/ecs_parser.cpp src/ecs_validation.cpp src/ecs_engine.cpp src/ecs_value.cpp src/ecs_runtime.cpp)
set(RAPIDFUZZ_ROOT "${DEPS}/rapidfuzz-cpp-3.3.4")
if(NOT EXISTS "${RAPIDFUZZ_ROOT}/rapidfuzz/distance/Levenshtein.hpp")
  message(FATAL_ERROR "RapidFuzz C++ 3.3.4 is missing; run npm run build:runtime to install the verified archive.")
endif()
add_subdirectory("${RAPIDFUZZ_ROOT}" "${CMAKE_CURRENT_BINARY_DIR}/rapidfuzz" EXCLUDE_FROM_ALL)
target_include_directories(ecs_core PUBLIC include "${DEPS}" "${DEPS}/boost_1_90_0" PRIVATE generated)
target_compile_definitions(ecs_core PUBLIC NOMINMAX WIN32_LEAN_AND_MEAN _WIN32_WINNT=0x0A00)
if(MSVC)
  target_compile_options(ecs_core PRIVATE /utf-8 /EHsc /W4)
endif()
add_library(runtime_core src/platform.cpp src/frame_hub.cpp src/shared_frames.cpp src/capture.cpp src/audio.cpp src/controller.cpp src/pokefinder_static.cpp src/pokefinder_iv.cpp src/frlg_rng.cpp src/frlg_data.cpp src/frlg_planner.cpp src/ocr.cpp src/ocr_business.cpp src/image_labels.cpp src/blink.cpp src/blink_recovery.cpp src/blink_timing.cpp src/keyboard.cpp)
add_library(boost_json STATIC src/boost_json.cpp)
target_sources(runtime_core PRIVATE src/shared_image.cpp)
target_include_directories(boost_json PUBLIC "${DEPS}/boost_1_90_0")
target_compile_definitions(boost_json PUBLIC BOOST_JSON_NO_LIB BOOST_CONTAINER_NO_LIB)
target_sources(runtime_core PRIVATE src/image_label_assets.cpp src/frlg_script_compute.cpp src/frlg_script_tables.cpp src/frlg_script_stateful.cpp src/script_host.cpp src/frlg_precalibration.cpp src/frlg_project.cpp src/frlg_project_libraries.cpp src/frlg_project_overlays.cpp src/frlg_project_template.cpp)
target_link_libraries(runtime_core PUBLIC boost_json)
target_sources(runtime_core PRIVATE src/frlg_ocr_names.cpp)
target_sources(runtime_core PRIVATE src/frlg_script_flow.cpp)
target_sources(runtime_core PRIVATE src/frlg_vote.cpp)
target_sources(runtime_core PRIVATE src/frlg_calibration.cpp src/frlg_calibration_bridge.cpp src/frlg_project_calibration.cpp)
target_sources(runtime_core PRIVATE src/frlg_main_reverse.cpp)
target_sources(runtime_core PRIVATE src/frlg_bingo.cpp)
target_sources(runtime_core PRIVATE src/frlg_egg_reverse.cpp)
target_sources(runtime_core PRIVATE src/frlg_audio.cpp)
target_sources(runtime_core PRIVATE src/audio_reader.cpp)
target_sources(runtime_core PRIVATE src/frlg_audio_observer.cpp)
target_sources(runtime_core PRIVATE src/frlg_script_bindings.cpp)
target_sources(runtime_core PRIVATE src/automation_utilities.cpp src/bdsp_delay.cpp)
target_sources(runtime_core PRIVATE src/bdsp_dialog.cpp src/automation_host.cpp)
target_sources(runtime_core PRIVATE src/bdsp_capture.cpp src/bdsp_tid.cpp)
target_sources(runtime_core PRIVATE src/bdsp_scripts.cpp src/bdsp_static_core.cpp src/bdsp_static.cpp)
target_sources(runtime_core PRIVATE src/bdsp_reverse.cpp src/bdsp_shiny.cpp)
target_sources(runtime_core PRIVATE src/bdsp_starter.cpp src/bdsp_observer.cpp)
target_link_libraries(runtime_core PRIVATE rapidfuzz::rapidfuzz)
target_sources(runtime_core PRIVATE src/frlg_project_common.cpp src/frlg_project_seeds.cpp src/frlg_project_prepare.cpp src/script_logs.cpp src/script_diagnostics.cpp src/fingerprint.cpp src/script_video.cpp)
target_sources(runtime_core PRIVATE src/frlg_project_policies.cpp)
target_include_directories(runtime_core PUBLIC include "${DEPS}" ${OpenCV_INCLUDE_DIRS} PRIVATE generated)
add_library(pokefinder_blink STATIC src/blink_rng.cpp src/bdsp_ids.cpp src/bdsp_munchlax.cpp)
target_include_directories(pokefinder_blink PRIVATE include "${DEPS}")
target_link_libraries(pokefinder_blink PUBLIC pokefinder_bdsp)
set_target_properties(pokefinder_blink PROPERTIES CXX_STANDARD 23)
target_compile_definitions(pokefinder_blink PRIVATE NOMINMAX WIN32_LEAN_AND_MEAN _WIN32_WINNT=0x0A00)
if(MSVC)
  target_compile_options(pokefinder_blink PRIVATE /utf-8 /EHsc /W4)
endif()
target_link_libraries(runtime_core PUBLIC pokefinder_bdsp pokefinder_blink onnxruntime clipper ecs_core)
target_compile_definitions(runtime_core PUBLIC NOMINMAX WIN32_LEAN_AND_MEAN _WIN32_WINNT=0x0A00)
target_link_libraries(runtime_core PUBLIC ${OpenCV_LIBS} mfplat mf mfuuid strmiids ole32 oleaut32 advapi32 ws2_32 bcrypt crypt32 winmm)
if(MSVC)
  target_compile_options(runtime_core PUBLIC /utf-8 /EHsc /W4)
  # Device/RNG roles must not load the inference DLL until OCR is constructed.
  target_link_libraries(runtime_core PUBLIC delayimp)
  target_link_options(runtime_core PUBLIC /DELAYLOAD:onnxruntime.dll)
endif()
add_executable(poke-runtime src/main.cpp)
target_link_libraries(poke-runtime PRIVATE runtime_core)
set(POKE_RUNTIME_OUTPUT_DIRECTORY "${CMAKE_CURRENT_SOURCE_DIR}/bin" CACHE PATH "Runtime executable output directory (use a staging directory while the app is running)")
set_target_properties(poke-runtime PROPERTIES RUNTIME_OUTPUT_DIRECTORY "${POKE_RUNTIME_OUTPUT_DIRECTORY}")
add_custom_command(TARGET poke-runtime POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_directory "${CMAKE_CURRENT_SOURCE_DIR}/assets/frlg" "$<TARGET_FILE_DIR:poke-runtime>/frlg"
  COMMAND ${CMAKE_COMMAND} -E copy_directory "${CMAKE_CURRENT_SOURCE_DIR}/assets/frlg-audio" "$<TARGET_FILE_DIR:poke-runtime>/frlg-audio"
  COMMAND "${NODE_EXECUTABLE}" "${CMAKE_CURRENT_SOURCE_DIR}/../tools/setup-native-ocr.mjs" "$<TARGET_FILE_DIR:poke-runtime>/ocr-models"
  COMMAND ${CMAKE_COMMAND} -E copy_if_different "${ORT_ROOT}/lib/onnxruntime_providers_shared.dll" "$<TARGET_FILE_DIR:poke-runtime>"
  COMMAND ${CMAKE_COMMAND} -E make_directory "$<TARGET_FILE_DIR:poke-runtime>/licenses"
  COMMAND ${CMAKE_COMMAND} -E copy_if_different "${ORT_ROOT}/LICENSE" "$<TARGET_FILE_DIR:poke-runtime>/licenses/onnxruntime-LICENSE.txt"
  COMMAND ${CMAKE_COMMAND} -E copy_if_different "${ORT_ROOT}/ThirdPartyNotices.txt" "$<TARGET_FILE_DIR:poke-runtime>/licenses/onnxruntime-ThirdPartyNotices.txt"
  COMMAND ${CMAKE_COMMAND} -E copy_if_different "${CMAKE_CURRENT_SOURCE_DIR}/../third_party/clipper/LICENSE" "$<TARGET_FILE_DIR:poke-runtime>/licenses/clipper-LICENSE.txt"
  COMMAND ${CMAKE_COMMAND} -E copy_if_different "${CMAKE_CURRENT_SOURCE_DIR}/../third_party/clipper/LICENSE.BSL-1.0.txt" "$<TARGET_FILE_DIR:poke-runtime>/licenses/clipper-LICENSE.BSL-1.0.txt"
  COMMAND ${CMAKE_COMMAND} -E copy_if_different "${CMAKE_CURRENT_SOURCE_DIR}/../third_party/rapidocr-reference/LICENSE" "$<TARGET_FILE_DIR:poke-runtime>/licenses/rapidocr-LICENSE.txt"
  COMMAND ${CMAKE_COMMAND} -E copy_if_different "${CMAKE_CURRENT_SOURCE_DIR}/../third_party/Project_Xs/LICENSE" "$<TARGET_FILE_DIR:poke-runtime>/licenses/Project_Xs-LICENSE.txt"
  COMMAND ${CMAKE_COMMAND} -E copy_if_different "${DEPS}/boost_1_90_0/LICENSE_1_0.txt" "$<TARGET_FILE_DIR:poke-runtime>/licenses/Boost-LICENSE_1_0.txt"
  COMMAND ${CMAKE_COMMAND} -E copy_if_different "${RAPIDFUZZ_ROOT}/LICENSE" "$<TARGET_FILE_DIR:poke-runtime>/licenses/RapidFuzz-LICENSE.txt"
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:poke-runtime> $<TARGET_FILE_DIR:poke-runtime> COMMAND_EXPAND_LISTS)
enable_testing()
add_executable(frlg-local-fixes-replay tests/frlg_local_fixes_replay.cpp)
target_link_libraries(frlg-local-fixes-replay PRIVATE runtime_core)
add_custom_command(TARGET frlg-local-fixes-replay POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:frlg-local-fixes-replay> $<TARGET_FILE_DIR:frlg-local-fixes-replay> COMMAND_EXPAND_LISTS)
add_executable(image-template-work-tests tests/image_template_work_tests.cpp)
target_link_libraries(image-template-work-tests PRIVATE runtime_core)
add_custom_command(TARGET image-template-work-tests POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:image-template-work-tests> $<TARGET_FILE_DIR:image-template-work-tests> COMMAND_EXPAND_LISTS)
add_test(NAME runtime-image-template-work COMMAND image-template-work-tests)
add_executable(image-frame-work-tests tests/image_frame_work_tests.cpp)
target_link_libraries(image-frame-work-tests PRIVATE runtime_core)
target_compile_definitions(image-frame-work-tests PRIVATE POKE_TEST_ROOT="${CMAKE_CURRENT_SOURCE_DIR}/..")
add_custom_command(TARGET image-frame-work-tests POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:image-frame-work-tests> $<TARGET_FILE_DIR:image-frame-work-tests> COMMAND_EXPAND_LISTS)
add_test(NAME runtime-image-frame-work COMMAND image-frame-work-tests)
set_tests_properties(runtime-image-frame-work PROPERTIES ENVIRONMENT "AUTO_POKE_OCR_MODELS=${DEPS}/ocr-models;OPENCV_LOG_LEVEL=ERROR")
add_executable(shared-image-tests tests/shared_image_tests.cpp)
target_link_libraries(shared-image-tests PRIVATE runtime_core)
add_custom_command(TARGET shared-image-tests POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:shared-image-tests> $<TARGET_FILE_DIR:shared-image-tests> COMMAND_EXPAND_LISTS)
add_test(NAME runtime-shared-image COMMAND shared-image-tests)
add_executable(stream-bytes-tests tests/stream_bytes_tests.cpp)
target_include_directories(stream-bytes-tests PRIVATE include)
add_test(NAME runtime-stream-bytes COMMAND stream-bytes-tests)
add_executable(fingerprint-work-tests tests/fingerprint_work_tests.cpp)
target_link_libraries(fingerprint-work-tests PRIVATE runtime_core)
add_custom_command(TARGET fingerprint-work-tests POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:fingerprint-work-tests> $<TARGET_FILE_DIR:fingerprint-work-tests> COMMAND_EXPAND_LISTS)
add_test(NAME runtime-fingerprint-work COMMAND fingerprint-work-tests)
add_executable(ecs-call-work-tests tests/ecs_call_work_tests.cpp)
target_link_libraries(ecs-call-work-tests PRIVATE runtime_core)
add_custom_command(TARGET ecs-call-work-tests POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:ecs-call-work-tests> $<TARGET_FILE_DIR:ecs-call-work-tests> COMMAND_EXPAND_LISTS)
add_test(NAME runtime-ecs-call-work COMMAND ecs-call-work-tests)
add_executable(frlg-reverse-work-tests tests/frlg_reverse_work_tests.cpp)
target_link_libraries(frlg-reverse-work-tests PRIVATE runtime_core)
add_custom_command(TARGET frlg-reverse-work-tests POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:frlg-reverse-work-tests> $<TARGET_FILE_DIR:frlg-reverse-work-tests> COMMAND_EXPAND_LISTS)
add_test(NAME runtime-frlg-reverse-work COMMAND frlg-reverse-work-tests)
add_executable(stop-wait-tests tests/stop_wait_tests.cpp)
target_link_libraries(stop-wait-tests PRIVATE runtime_core)
add_custom_command(TARGET stop-wait-tests POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:stop-wait-tests> $<TARGET_FILE_DIR:stop-wait-tests> COMMAND_EXPAND_LISTS)
add_test(NAME runtime-stop-wait COMMAND stop-wait-tests)
set_tests_properties(runtime-stop-wait PROPERTIES TIMEOUT 15)
add_executable(frlg-project-text-tests tests/frlg_project_text_tests.cpp)
target_link_libraries(frlg-project-text-tests PRIVATE runtime_core)
add_custom_command(TARGET frlg-project-text-tests POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:frlg-project-text-tests> $<TARGET_FILE_DIR:frlg-project-text-tests> COMMAND_EXPAND_LISTS)
add_test(NAME runtime-frlg-project-text COMMAND frlg-project-text-tests)
add_executable(bdsp-capture-replay tests/bdsp_capture_replay.cpp)
target_link_libraries(bdsp-capture-replay PRIVATE runtime_core)
add_custom_command(TARGET bdsp-capture-replay POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:bdsp-capture-replay> $<TARGET_FILE_DIR:bdsp-capture-replay> COMMAND_EXPAND_LISTS)
add_executable(bdsp-tid-replay tests/bdsp_tid_replay.cpp)
add_executable(bdsp-static-core-replay tests/bdsp_static_core_replay.cpp)
add_executable(bdsp-static-replay tests/bdsp_static_replay.cpp)
add_executable(bdsp-starter-replay tests/bdsp_starter_replay.cpp)
add_executable(bdsp-observer-replay tests/bdsp_observer_replay.cpp)
add_executable(bdsp-reverse-replay tests/bdsp_reverse_replay.cpp)
add_executable(bdsp-shiny-replay tests/bdsp_shiny_replay.cpp)
add_executable(bdsp-static-session-replay tests/bdsp_static_session_replay.cpp)
target_link_libraries(bdsp-static-session-replay PRIVATE runtime_core)
add_custom_command(TARGET bdsp-static-session-replay POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:bdsp-static-session-replay> $<TARGET_FILE_DIR:bdsp-static-session-replay> COMMAND_EXPAND_LISTS)
target_link_libraries(bdsp-shiny-replay PRIVATE runtime_core)
add_custom_command(TARGET bdsp-shiny-replay POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:bdsp-shiny-replay> $<TARGET_FILE_DIR:bdsp-shiny-replay> COMMAND_EXPAND_LISTS)
target_link_libraries(bdsp-reverse-replay PRIVATE runtime_core)
add_custom_command(TARGET bdsp-reverse-replay POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:bdsp-reverse-replay> $<TARGET_FILE_DIR:bdsp-reverse-replay> COMMAND_EXPAND_LISTS)
target_link_libraries(bdsp-observer-replay PRIVATE runtime_core)
add_custom_command(TARGET bdsp-observer-replay POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:bdsp-observer-replay> $<TARGET_FILE_DIR:bdsp-observer-replay> COMMAND_EXPAND_LISTS)
target_link_libraries(bdsp-starter-replay PRIVATE runtime_core)
add_custom_command(TARGET bdsp-starter-replay POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:bdsp-starter-replay> $<TARGET_FILE_DIR:bdsp-starter-replay> COMMAND_EXPAND_LISTS)
target_link_libraries(bdsp-static-replay PRIVATE runtime_core)
add_custom_command(TARGET bdsp-static-replay POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:bdsp-static-replay> $<TARGET_FILE_DIR:bdsp-static-replay> COMMAND_EXPAND_LISTS)
target_link_libraries(bdsp-static-core-replay PRIVATE runtime_core)
add_custom_command(TARGET bdsp-static-core-replay POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:bdsp-static-core-replay> $<TARGET_FILE_DIR:bdsp-static-core-replay> COMMAND_EXPAND_LISTS)
target_link_libraries(bdsp-tid-replay PRIVATE runtime_core)
add_custom_command(TARGET bdsp-tid-replay POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:bdsp-tid-replay> $<TARGET_FILE_DIR:bdsp-tid-replay> COMMAND_EXPAND_LISTS)
add_executable(bdsp-tid-session-replay tests/bdsp_tid_session_replay.cpp)
target_link_libraries(bdsp-tid-session-replay PRIVATE runtime_core)
add_custom_command(TARGET bdsp-tid-session-replay POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:bdsp-tid-session-replay> $<TARGET_FILE_DIR:bdsp-tid-session-replay> COMMAND_EXPAND_LISTS)
add_executable(bdsp-services-replay tests/bdsp_services_replay.cpp)
target_link_libraries(bdsp-services-replay PRIVATE runtime_core)
add_custom_command(TARGET bdsp-services-replay POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:bdsp-services-replay> $<TARGET_FILE_DIR:bdsp-services-replay> COMMAND_EXPAND_LISTS)
add_executable(script-frame-source tests/script_frame_source.cpp)
target_link_libraries(script-frame-source PRIVATE runtime_core)
add_custom_command(TARGET script-frame-source POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:script-frame-source> $<TARGET_FILE_DIR:script-frame-source> COMMAND_EXPAND_LISTS)
add_executable(ecs-runtime-tests tests/ecs_runtime_tests.cpp)
target_link_libraries(ecs-runtime-tests PRIVATE runtime_core)
add_custom_command(TARGET ecs-runtime-tests POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:ecs-runtime-tests> $<TARGET_FILE_DIR:ecs-runtime-tests> COMMAND_EXPAND_LISTS)
add_test(NAME runtime-ecs COMMAND ecs-runtime-tests "${CMAKE_CURRENT_SOURCE_DIR}/../tests/fixtures/ecs-reference.json")
add_executable(runtime-tests tests/core_tests.cpp)
target_link_libraries(runtime-tests PRIVATE runtime_core)
add_custom_command(TARGET runtime-tests POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:runtime-tests> $<TARGET_FILE_DIR:runtime-tests> COMMAND_EXPAND_LISTS)
add_test(NAME runtime-core COMMAND runtime-tests)
add_executable(audio-tests tests/audio_tests.cpp)
target_link_libraries(audio-tests PRIVATE runtime_core)
add_custom_command(TARGET audio-tests POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:audio-tests> $<TARGET_FILE_DIR:audio-tests> COMMAND_EXPAND_LISTS)
add_test(NAME runtime-audio COMMAND audio-tests)
add_executable(ocr-business-tests tests/ocr_business_tests.cpp)
target_link_libraries(ocr-business-tests PRIVATE runtime_core)
add_custom_command(TARGET ocr-business-tests POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:ocr-business-tests> $<TARGET_FILE_DIR:ocr-business-tests> COMMAND_EXPAND_LISTS)
add_test(NAME runtime-ocr-business COMMAND ocr-business-tests "${CMAKE_CURRENT_SOURCE_DIR}/../tests/fixtures/ocr/business-reference.json")
add_executable(image-label-tests tests/image_label_tests.cpp)
target_link_libraries(image-label-tests PRIVATE runtime_core)
add_custom_command(TARGET image-label-tests POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:image-label-tests> $<TARGET_FILE_DIR:image-label-tests> COMMAND_EXPAND_LISTS)
add_test(NAME runtime-image-label COMMAND image-label-tests "${CMAKE_CURRENT_SOURCE_DIR}/../tests/fixtures/image-labels/reference.json")
add_executable(blink-tests tests/blink_tests.cpp)
target_link_libraries(blink-tests PRIVATE runtime_core)
add_custom_command(TARGET blink-tests POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:blink-tests> $<TARGET_FILE_DIR:blink-tests> COMMAND_EXPAND_LISTS)
add_test(NAME runtime-blink COMMAND blink-tests "${CMAKE_CURRENT_SOURCE_DIR}/../tests/fixtures/blink/reference.json")
add_executable(frlg-stateful-tests tests/frlg_stateful_tests.cpp)
target_link_libraries(frlg-stateful-tests PRIVATE runtime_core)
add_custom_command(TARGET frlg-stateful-tests POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:frlg-stateful-tests> $<TARGET_FILE_DIR:frlg-stateful-tests> COMMAND_EXPAND_LISTS)
add_test(NAME runtime-frlg-stateful COMMAND frlg-stateful-tests "${CMAKE_CURRENT_SOURCE_DIR}/../tests/fixtures/frlg-script-tables/project")
add_executable(frlg-calibration-tests tests/frlg_calibration_tests.cpp)
target_link_libraries(frlg-calibration-tests PRIVATE runtime_core)
add_custom_command(TARGET frlg-calibration-tests POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:frlg-calibration-tests> $<TARGET_FILE_DIR:frlg-calibration-tests> COMMAND_EXPAND_LISTS)
add_test(NAME runtime-frlg-calibration-v2 COMMAND frlg-calibration-tests "${CMAKE_CURRENT_SOURCE_DIR}/../tests/fixtures/frlg-policy3-real.json")
add_executable(frlg-audio-tests tests/frlg_audio_tests.cpp)
target_link_libraries(frlg-audio-tests PRIVATE runtime_core)
add_custom_command(TARGET frlg-audio-tests POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:frlg-audio-tests> $<TARGET_FILE_DIR:frlg-audio-tests> COMMAND_EXPAND_LISTS)
add_test(NAME runtime-frlg-audio COMMAND frlg-audio-tests "${CMAKE_CURRENT_SOURCE_DIR}/assets/frlg-audio")
add_executable(frlg-workflow-replay tests/frlg_workflow_replay.cpp)
target_link_libraries(frlg-workflow-replay PRIVATE runtime_core)
add_custom_command(TARGET frlg-workflow-replay POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:frlg-workflow-replay> $<TARGET_FILE_DIR:frlg-workflow-replay> COMMAND_EXPAND_LISTS)
add_executable(keyboard-tests tests/keyboard_tests.cpp)
target_link_libraries(keyboard-tests PRIVATE runtime_core)
add_custom_command(TARGET keyboard-tests POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_if_different $<TARGET_RUNTIME_DLLS:keyboard-tests> $<TARGET_FILE_DIR:keyboard-tests> COMMAND_EXPAND_LISTS)
add_test(NAME runtime-keyboard COMMAND keyboard-tests "${CMAKE_CURRENT_SOURCE_DIR}/../tests/fixtures/keyboard-reference.json")
add_executable(windows-keyboard-probe tests/windows_keyboard_probe.cpp)
target_include_directories(windows-keyboard-probe PRIVATE "${DEPS}")
target_compile_definitions(windows-keyboard-probe PRIVATE NOMINMAX WIN32_LEAN_AND_MEAN _WIN32_WINNT=0x0A00)
if(MSVC)
  target_compile_options(windows-keyboard-probe PRIVATE /utf-8 /EHsc /W4)
endif()
