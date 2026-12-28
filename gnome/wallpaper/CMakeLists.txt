cmake_minimum_required(VERSION 3.19)
project(caelestia-gnome-wallpaper LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

find_package(Qt6 REQUIRED COMPONENTS Gui)
find_package(caelestia REQUIRED)

add_executable(caelestia-gnome-wallpaper main.cpp)
target_link_libraries(caelestia-gnome-wallpaper PRIVATE Qt6::Gui caelestia::caelestia)
install(TARGETS caelestia-gnome-wallpaper)
