#ifndef CANVASIPC_H
#define CANVASIPC_H

#include <QByteArray>
#include <QLocalServer>
#include <QLocalSocket>
#include <QObject>
#include <QString>
#include <QTimer>
#include <atomic>
#include <cstdint>

#include "inkbridge.h"

namespace CanvasProtocol {
constexpr quint8 TypePenSample = 1;
constexpr quint8 TypeToolCommand = 2;
constexpr quint8 TypeStatus = 3;
constexpr quint8 TypeHoverConfig = 4;
constexpr char HelloMagic[4] = {'S', 'B', 'C', 'S'};
constexpr quint16 Version = 1;

constexpr quint8 ToolRestore = 0;
constexpr quint8 ToolPen = 1;
constexpr quint8 ToolEraser = 2;

constexpr quint8 StatusReady = 1;
constexpr quint8 StatusActive = 2;
constexpr quint8 StatusError = 3;

QByteArray encodeHello();
QByteArray encodePenSample(const InkPenSample &sample);
QByteArray encodeToolCommand(quint8 tool);
QByteArray encodeStatus(quint8 code);
QByteArray encodeHoverConfig(quint8 style, bool always);
}

class CanvasIpc : public QObject
{
    Q_OBJECT
public:
    static constexpr quint32 RingSize = 4096;
    static constexpr qint64 HighWaterBytes = 64 * 1024;

    explicit CanvasIpc(QObject *parent = nullptr);
    ~CanvasIpc() override;

    bool listen(const QString &socketPath, QString *error = nullptr);
    void closeServer();
    QString socketPath() const { return m_socketPath; }
    bool isClientConnected() const;

    void registerSink(InkStylus *handle);
    void unregisterSink();

    // Called from the Rust callback thread while the core handle is locked.
    // Non-blocking: copies into the bounded ring and drops on overflow.
    void pushSample(const InkPenSample &sample) noexcept;

    quint64 droppedSamples() const { return m_dropped.load(std::memory_order_relaxed); }
    void resetDroppedSamples() { m_dropped.store(0, std::memory_order_relaxed); }

    // Style: 0 ring+dot, 1 ring, 2 dot, 3 crosshair. Sent on connect and live updates.
    void setHoverConfig(quint8 style, bool always);

public slots:
    void disconnectClient();
    void sendToolCommand(quint8 tool);

signals:
    void clientConnected();
    void clientDisconnected();
    void statusChanged(quint8 code);
    void errorOccurred(const QString &message);
    void droppedSamplesChanged();

private slots:
    void onNewConnection();
    void onSocketConnected();
    void onSocketDisconnected();
    void onSocketReadyRead();
    void drainSamples();

private:
    static void sinkThunk(void *ctx, const InkPenSample *sample);
    void dropPending();

    QLocalServer m_server;
    QLocalSocket *m_socket = nullptr;
    QTimer m_drainTimer;
    QString m_socketPath;
    QByteArray m_rxBuffer;

    InkPenSample m_ring[RingSize];
    std::atomic<quint32> m_write{0};
    std::atomic<quint32> m_read{0};
    std::atomic<bool> m_clientReady{false};
    std::atomic<quint64> m_dropped{0};
    quint64 m_reportedDropped = 0;

    InkStylus *m_sinkHandle = nullptr;
    quint8 m_txLastTool = 0;
    bool m_txWasTouching = false;
    quint8 m_hoverStyle = 0;
    bool m_hoverAlways = false;
};

#endif // CANVASIPC_H
