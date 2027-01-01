#include "canvasipc.h"

#include <QFile>
#include <cstddef>
#include <cstring>

static_assert(sizeof(InkPenSample) == 32, "InkPenSample wire layout changed");
static_assert(offsetof(InkPenSample, hovering) == 23, "InkPenSample hover field moved");
static_assert(offsetof(InkPenSample, timestamp_ns) == 24, "InkPenSample padding changed");

namespace {
void appendU8(QByteArray &out, quint8 v)
{
    out.append(char(v));
}

void appendU16(QByteArray &out, quint16 v)
{
    out.append(char(v & 0xff));
    out.append(char((v >> 8) & 0xff));
}

void appendU32(QByteArray &out, quint32 v)
{
    for (int i = 0; i < 4; ++i) out.append(char((v >> (8 * i)) & 0xff));
}

void appendI32(QByteArray &out, qint32 v)
{
    appendU32(out, static_cast<quint32>(v));
}

void appendF32(QByteArray &out, float v)
{
    quint32 bits = 0;
    std::memcpy(&bits, &v, sizeof(bits));
    appendU32(out, bits);
}

void appendU64(QByteArray &out, quint64 v)
{
    for (int i = 0; i < 8; ++i) out.append(char((v >> (8 * i)) & 0xff));
}
}

namespace CanvasProtocol {

QByteArray encodeHello()
{
    QByteArray out;
    out.reserve(6);
    out.append(HelloMagic, 4);
    appendU16(out, Version);
    return out;
}

QByteArray encodePenSample(const InkPenSample &s)
{
    // Explicit little-endian serialization keeps padding out of the stream.
    QByteArray out;
    out.reserve(33);
    appendU8(out, TypePenSample);
    appendI32(out, s.x);
    appendI32(out, s.y);
    appendF32(out, s.pressure);
    appendI32(out, s.tilt_x);
    appendI32(out, s.tilt_y);
    appendU8(out, s.tool);
    appendU8(out, s.touching);
    appendU8(out, s.button_pressed);
    appendU8(out, s.hovering);
    appendU64(out, s.timestamp_ns);
    return out;
}

QByteArray encodeToolCommand(quint8 tool)
{
    QByteArray out;
    out.reserve(2);
    appendU8(out, TypeToolCommand);
    appendU8(out, tool);
    return out;
}

QByteArray encodeStatus(quint8 code)
{
    QByteArray out;
    out.reserve(2);
    appendU8(out, TypeStatus);
    appendU8(out, code);
    return out;
}

QByteArray encodeHoverConfig(quint8 style, bool always)
{
    QByteArray out;
    out.reserve(3);
    appendU8(out, TypeHoverConfig);
    appendU8(out, style);
    appendU8(out, always ? 1 : 0);
    return out;
}

} // namespace CanvasProtocol

CanvasIpc::CanvasIpc(QObject *parent)
    : QObject(parent)
{
    m_drainTimer.setInterval(4);
    m_drainTimer.setTimerType(Qt::PreciseTimer);
    connect(&m_drainTimer, &QTimer::timeout, this, &CanvasIpc::drainSamples);
    connect(&m_server, &QLocalServer::newConnection, this, &CanvasIpc::onNewConnection);
}

CanvasIpc::~CanvasIpc()
{
    unregisterSink();
    closeServer();
}

bool CanvasIpc::listen(const QString &socketPath, QString *error)
{
    closeServer();
    m_socketPath = socketPath;
    QFile::remove(m_socketPath);
    if (!m_server.listen(m_socketPath)) {
        const QString msg = QStringLiteral("Could not listen on %1: %2")
            .arg(m_socketPath, m_server.errorString());
        if (error) *error = msg;
        emit errorOccurred(msg);
        return false;
    }
    m_drainTimer.start();
    return true;
}

void CanvasIpc::closeServer()
{
    m_drainTimer.stop();
    disconnectClient();
    if (m_server.isListening()) m_server.close();
    if (!m_socketPath.isEmpty()) {
        QFile::remove(m_socketPath);
        m_socketPath.clear();
    }
    m_clientReady.store(false, std::memory_order_release);
    dropPending();
}

bool CanvasIpc::isClientConnected() const
{
    return m_socket && m_socket->state() == QLocalSocket::ConnectedState;
}

void CanvasIpc::registerSink(InkStylus *handle)
{
    m_sinkHandle = handle;
#ifdef USE_RUST_CORE
    ink_stylus_set_canvas_sink(handle, &CanvasIpc::sinkThunk, this);
#else
    Q_UNUSED(handle);
#endif
}

void CanvasIpc::unregisterSink()
{
#ifdef USE_RUST_CORE
    if (m_sinkHandle) ink_stylus_set_canvas_sink(m_sinkHandle, nullptr, nullptr);
#endif
    m_sinkHandle = nullptr;
    m_clientReady.store(false, std::memory_order_release);
}

void CanvasIpc::sinkThunk(void *ctx, const InkPenSample *sample)
{
    if (!ctx || !sample) return;
    static_cast<CanvasIpc *>(ctx)->pushSample(*sample);
}

void CanvasIpc::pushSample(const InkPenSample &sample) noexcept
{
    if (!m_clientReady.load(std::memory_order_acquire)) return;
    const quint32 w = m_write.load(std::memory_order_relaxed);
    const quint32 r = m_read.load(std::memory_order_acquire);
    if (w - r >= RingSize) {
        m_dropped.fetch_add(1, std::memory_order_relaxed);
        return;
    }
    m_ring[w & (RingSize - 1)] = sample;
    m_write.store(w + 1, std::memory_order_release);
}

void CanvasIpc::dropPending()
{
    m_read.store(m_write.load(std::memory_order_acquire), std::memory_order_release);
}

void CanvasIpc::onNewConnection()
{
    while (QLocalSocket *next = m_server.nextPendingConnection()) {
        if (m_socket) {
            m_socket->disconnect(this);
            m_socket->abort();
            m_socket->deleteLater();
        }
        m_socket = next;
        // Qt 5's QLocalSocket has no LowLatencyOption; the local drain timer and
        // non-blocking write path keep samples unbuffered.
        connect(m_socket, &QLocalSocket::connected, this, &CanvasIpc::onSocketConnected);
        connect(m_socket, &QLocalSocket::disconnected, this, &CanvasIpc::onSocketDisconnected);
        connect(m_socket, &QLocalSocket::readyRead, this, &CanvasIpc::onSocketReadyRead);
        if (m_socket->state() == QLocalSocket::ConnectedState) onSocketConnected();
    }
}

void CanvasIpc::onSocketConnected()
{
    if (!m_socket) return;
    if (m_clientReady.load(std::memory_order_acquire)) return;
    m_socket->write(CanvasProtocol::encodeHello());
    m_socket->write(CanvasProtocol::encodeHoverConfig(m_hoverStyle, m_hoverAlways));
    m_socket->flush();
    dropPending();
    m_txLastTool = 0;
    m_txWasTouching = false;
    m_rxBuffer.clear();
    m_clientReady.store(true, std::memory_order_release);
    emit clientConnected();
}

void CanvasIpc::onSocketDisconnected()
{
    m_clientReady.store(false, std::memory_order_release);
    dropPending();
    emit clientDisconnected();
}

void CanvasIpc::disconnectClient()
{
    m_clientReady.store(false, std::memory_order_release);
    if (m_socket) {
        m_socket->disconnect(this);
        m_socket->abort();
        m_socket->deleteLater();
        m_socket = nullptr;
    }
    dropPending();
}

void CanvasIpc::onSocketReadyRead()
{
    if (!m_socket) return;
    m_rxBuffer.append(m_socket->readAll());
    while (m_rxBuffer.size() >= 2) {
        if (static_cast<quint8>(m_rxBuffer.at(0)) != CanvasProtocol::TypeStatus) {
            emit errorOccurred(QStringLiteral("Unexpected message from native canvas"));
            m_rxBuffer.clear();
            break;
        }
        const quint8 code = static_cast<quint8>(m_rxBuffer.at(1));
        m_rxBuffer.remove(0, 2);
        emit statusChanged(code);
    }
}

void CanvasIpc::sendToolCommand(quint8 tool)
{
    if (!m_clientReady.load(std::memory_order_acquire) || !m_socket) return;
    m_socket->write(CanvasProtocol::encodeToolCommand(tool));
    if (m_socket->bytesToWrite() > 0) m_socket->flush();
}

void CanvasIpc::setHoverConfig(quint8 style, bool always)
{
    m_hoverStyle = style;
    m_hoverAlways = always;
    if (m_clientReady.load(std::memory_order_acquire) && m_socket
        && m_socket->state() == QLocalSocket::ConnectedState) {
        m_socket->write(CanvasProtocol::encodeHoverConfig(m_hoverStyle, m_hoverAlways));
        if (m_socket->bytesToWrite() > 0) m_socket->flush();
    }
}

void CanvasIpc::drainSamples()
{
    if (!m_socket || !m_clientReady.load(std::memory_order_acquire)) return;
    if (m_socket->state() != QLocalSocket::ConnectedState) return;

    quint32 r = m_read.load(std::memory_order_acquire);
    const quint32 w = m_write.load(std::memory_order_acquire);
    if (r == w) {
        if (m_socket->bytesToWrite() > 0) m_socket->flush();
        return;
    }

    while (r != w) {
        const InkPenSample &s = m_ring[r & (RingSize - 1)];
        QByteArray bytes;
        bytes.reserve(35);
        if (s.touching) {
            if (s.tool != m_txLastTool) {
                bytes.append(CanvasProtocol::encodeToolCommand(s.tool));
                m_txLastTool = s.tool;
            }
            bytes.append(CanvasProtocol::encodePenSample(s));
            m_txWasTouching = true;
        } else {
            bytes.append(CanvasProtocol::encodePenSample(s));
            if (m_txWasTouching && m_txLastTool != 0) {
                bytes.append(CanvasProtocol::encodeToolCommand(CanvasProtocol::ToolRestore));
                m_txLastTool = 0;
            }
            m_txWasTouching = false;
        }

        if (m_socket->bytesToWrite() + bytes.size() > HighWaterBytes) {
            m_dropped.fetch_add(w - r, std::memory_order_relaxed);
            r = w;
            break;
        }
        m_socket->write(bytes);
        ++r;
    }

    m_read.store(r, std::memory_order_release);
    if (m_socket->bytesToWrite() > 0) m_socket->flush();

    const quint64 dropped = m_dropped.load(std::memory_order_relaxed);
    if (dropped != m_reportedDropped) {
        m_reportedDropped = dropped;
        emit droppedSamplesChanged();
    }
}
