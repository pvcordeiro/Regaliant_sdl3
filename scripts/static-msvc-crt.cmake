# Match the static MSVC runtime and source-path remapping used by Regaliant's Rust release build.
# This is a CMake toolchain file; Cargo provides the target and cache paths to build scripts.
if(NOT "$ENV{CARGO_CFG_TARGET_ENV}" STREQUAL "msvc")
  return()
endif()

set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>" CACHE STRING "" FORCE)

get_filename_component(_regaliant_root "${CMAKE_CURRENT_LIST_DIR}/.." ABSOLUTE)
file(TO_CMAKE_PATH "${_regaliant_root}" _regaliant_root)
# SDL's assertions otherwise embed __FILE__ in the executable. SDL_FILE is specifically exposed
# for builds that must not publish the source/build-machine path; use a neutral label here.
set(_regaliant_pathmap " /DSDL_FILE=\\\"SDL\\\" /pathmap:\"${_regaliant_root}=ds\"")

if(DEFINED ENV{CARGO_HOME} AND NOT "$ENV{CARGO_HOME}" STREQUAL "")
  file(TO_CMAKE_PATH "$ENV{CARGO_HOME}" _cargo_home)
  string(APPEND _regaliant_pathmap " /pathmap:\"${_cargo_home}=cargo\"")
endif()

if(DEFINED ENV{USERPROFILE} AND NOT "$ENV{USERPROFILE}" STREQUAL "")
  file(TO_CMAKE_PATH "$ENV{USERPROFILE}" _user_profile)
  string(APPEND _regaliant_pathmap " /pathmap:\"${_user_profile}=home\"")
endif()

string(APPEND CMAKE_C_FLAGS_INIT "${_regaliant_pathmap}")
string(APPEND CMAKE_CXX_FLAGS_INIT "${_regaliant_pathmap}")
