// Sets Caelestia's wallpaper and, for a dynamic scheme, the colours that go with it.
#include <qguiapplication.h>
#include <qtimer.h>

#include <caelestia/config/config.hpp>
#include <caelestia/wallpaper/wallpaper.hpp>

#include <cstdio>
#include <cstdlib>

// By now the wallpaper and colours are saved. A normal exit destroys Qt's database code while
// Caelestia's cache thread may still be using it, which crashes.
[[noreturn]] static void quit(int status) {
    std::fflush(nullptr);
    std::_Exit(status);
}

int main(int argc, char* argv[]) {
    const QGuiApplication app(argc, argv);
    if (argc != 2)
        return 2;

    // From within the event loop, because it can fail at once.
    QTimer::singleShot(0, [&argv] {
        const auto smart = caelestia::config::Config::instance().scheme().smart();
        caelestia::wallpaper::set(QString::fromLocal8Bit(argv[1]), smart)
            .then(qApp, [] {
                quit(0);
            })
            .onFailed(qApp, [](const std::exception& e) {
                std::fprintf(stderr, "%s\n", e.what());
                quit(1);
            });
    });
    return QCoreApplication::exec();
}
