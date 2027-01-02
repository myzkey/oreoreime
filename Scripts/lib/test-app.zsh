# Sourced by the scripts that run a test program as an app of its own.
# task_finish_test_app APP EXECUTABLE IDENTIFIER [NAME]: gives the bundle at APP,
# whose Contents/MacOS holds EXECUTABLE, an Info.plist and an ad-hoc signature.
task_finish_test_app() {
    local app=$1 executable=$2 identifier=$3 name=${4:-$2}
    cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>$identifier</string><key>CFBundleExecutable</key><string>$executable</string><key>CFBundleName</key><string>$name</string><key>CFBundlePackageType</key><string>APPL</string><key>NSPrincipalClass</key><string>NSApplication</string></dict></plist>
PLIST
    codesign --force --sign - "$app"
}
