# Match the static MSVC runtime and source-path remapping used by Regaliant's Rust release build.
# This is a CMake toolchain file; Cargo provides the target and cache paths to build scripts.
if(NOT "$ENV{CARGO_CFG_TARGET_ENV}" STREQUAL "msvc")
  return()
endif()

set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>" CACHE STRING "" FORCE)

get_filename_component(_regaliant_root "${CMAKE_CURRENT_LIST_DIR}/.." ABSOLUTE)
file(TO_CMAKE_PATH "${_regaliant_root}" _regaliant_root)
# SDL's assertions otherwise embed __FILE__ in the executable. Override both supported SDL
# filename macros explicitly; the SDL_ASSERT_FILE override also covers SDL versions that define
# it independently of SDL_FILE. Keep the MSVC path map as a second line of defense for debug data.
set(_regaliant_pathmap " /DSDL_FILE=\\\"SDL\\\" /DSDL_ASSERT_FILE=\\\"SDL\\\" /pathmap:\"${_regaliant_root}=ds\"")

if(DEFINED ENV{CARGO_HOME} AND NOT "$ENV{CARGO_HOME}" STREQUAL "")
  file(TO_CMAKE_PATH "$ENV{CARGO_HOME}" _cargo_home)
  string(APPEND _regaliant_pathmap " /pathmap:\"${_cargo_home}=cargo\"")
endif()

if(DEFINED ENV{USERPROFILE} AND NOT "$ENV{USERPROFILE}" STREQUAL "")
  file(TO_CMAKE_PATH "$ENV{USERPROFILE}" _user_profile)
  string(APPEND _regaliant_pathmap " /pathmap:\"${_user_profile}=home\"")
endif()

# Set the cache variables consumed by SDL's CMake build directly. Some nested CMake projects
# initialize their language flags before CMAKE_*_FLAGS_INIT from a toolchain file takes effect;
# in that case SDL's assertion records retain absolute source paths despite the intended overrides.
if(NOT DEFINED REGALIANT_PATHMAP_FLAGS_APPLIED)
  set(CMAKE_C_FLAGS "${CMAKE_C_FLAGS}${_regaliant_pathmap}" CACHE STRING "" FORCE)
  set(CMAKE_CXX_FLAGS "${CMAKE_CXX_FLAGS}${_regaliant_pathmap}" CACHE STRING "" FORCE)
  set(REGALIANT_PATHMAP_FLAGS_APPLIED TRUE CACHE INTERNAL "" FORCE)
endif()
