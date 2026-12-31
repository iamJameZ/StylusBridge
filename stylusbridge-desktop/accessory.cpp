#include "accessory.h"
#include "linux-adk.h"
#include "packetdecoder.h"
#include "virtualstylus.h"
#include "debugflag.h"
#ifdef USE_RUST_CORE
#include "inkbridge.h"
#endif

#include <iostream>
#include <vector>
#include <atomic>
#include <libusb-1.0/libusb.h>
#include <QDebug>

using namespace std;

namespace InkBridge {
    volatile std::atomic<bool> stop_acc(false);
}

#define AOA_ACCESSORY_INTERFACE 0
#define AOA_ACCESSORY_EP_IN     0x81

#ifdef USE_RUST_CORE
static InkStylus *g_rustStylus = nullptr;
void setAccessoryRustStylus(InkStylus *stylus) { g_rustStylus = stylus; }
#endif

// ----------------------------------------------------------------------------
// Main Capture Loop
// ----------------------------------------------------------------------------
void accessory_main(InkBridge::UsbConnection* conn, VirtualStylus* virtualStylus)
{
    if (!conn || !virtualStylus) return;

    int ret = 0;
    int transferred = 0;
    unsigned char acc_buf[512]; 

    // Tracker variables to filter out redundant coordinate data
    int lastAction = -1;
    int lastTool = -1;

    ret = libusb_claim_interface(conn->getHandle(), AOA_ACCESSORY_INTERFACE);
    if (ret != 0) {
        cerr << "Error claiming interface: " << libusb_error_name(ret) << endl;
        return;
    }

    cout << "Accessory interface claimed. Starting capture loop..." << endl;

#ifndef USE_RUST_CORE
    PacketDecoder decoder;
    decoder.onHeartbeat = [virtualStylus] { virtualStylus->noteStreamAlive(); };
    decoder.onTabletSize = [virtualStylus](int w, int h) { virtualStylus->setTabletSize(w, h); };
    decoder.onEvent = [&](AccessoryEventData& eventData) {
        // Only print when the action or tool changes, not on every move.
        if (InkBridge::debugMode &&
            (eventData.action != lastAction || eventData.toolType != lastTool)) {
            qDebug() << "--- STATE CHANGE ---"
                     << "Action:" << eventData.action
                     << "Tool:" << eventData.toolType;
            lastAction = eventData.action;
            lastTool = eventData.toolType;
        }
        virtualStylus->handleAccessoryEventData(&eventData);
    };
#else
    Q_UNUSED(lastAction);
    Q_UNUSED(lastTool);
#endif

    while (!InkBridge::stop_acc) {
        ret = libusb_bulk_transfer(conn->getHandle(),
                                   AOA_ACCESSORY_EP_IN,
                                   acc_buf,
                                   sizeof(acc_buf),
                                   &transferred,
                                   200);

        if (ret < 0) {
            if (ret == LIBUSB_ERROR_TIMEOUT) continue; 
            if (ret == LIBUSB_ERROR_NO_DEVICE) {
                cout << "Device disconnected." << endl;
                break;
            }
            cerr << "Bulk transfer error: " << libusb_error_name(ret) << endl;
            break;
        }

        if (transferred == 0) continue;

#ifdef USE_RUST_CORE
        int flags = ink_stylus_feed(g_rustStylus, acc_buf, static_cast<size_t>(transferred));
        if (flags & 2) {
            int32_t w = 0, h = 0;
            if (ink_stylus_tablet_size(g_rustStylus, &w, &h))
                virtualStylus->setTabletSize(w, h);
        }
#else
        decoder.feed(acc_buf, static_cast<size_t>(transferred));
#endif
    }

    // Never leave a stroke stuck down when the cable is pulled mid-stroke.
#ifdef USE_RUST_CORE
    ink_stylus_release_pen(g_rustStylus);
#else
    virtualStylus->releasePen();
#endif
    cout << "Capture loop finished." << endl;
}

// Legacy parser (unchanged, strictly for compilation)
bool parseAccessoryEventDataLine(const string &line, AccessoryEventData * accessoryEventData) {
    return false; // Disabled for now
}