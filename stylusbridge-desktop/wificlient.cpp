#include "wificlient.h"

#include <QCryptographicHash>
#include <QDebug>
#include <QMessageAuthenticationCode>
#include <QNetworkDatagram>
#include <QNetworkInterface>
#include <QNetworkProxy>
#include <QRandomGenerator>
#include <QMetaObject>
#ifdef USE_RUST_WIFI
#include "inkbridge.h"
#endif

// Handshake format: see WifiHandshake.kt, which must match.
static const QByteArray MAGIC        = "INKB";
static constexpr char   VERSION      = 2;
static constexpr int    NONCE_SIZE   = 16;
static constexpr int    MAC_SIZE     = 32;
static constexpr int    HELLO_SIZE   = 4 + 1 + NONCE_SIZE;
static constexpr int    RESULT_SIZE  = 1 + MAC_SIZE;

// Finding the tablet, see WifiDiscoveryResponder.kt: magic, version, 'Q' for the
// question or 'A' for the answer, and a random token that the answer repeats.
static constexpr int TOKEN_SIZE = 8;
static constexpr int PROBE_SIZE = 4 + 1 + 1 + TOKEN_SIZE;
static constexpr int NOT_FOUND_MS = 6000;

static constexpr int RETRY_MS     = 1000;
static constexpr int DEADLINE_MS  = 4000;
static constexpr int KEEPALIVE_MS = 1000;
// Going silent this soon after pen input counts as "while drawing", and twice
// within this time is a pattern. The tablet itself sends every 100 ms.
static constexpr int DRAWING_MS = 1500;
static constexpr int PATTERN_MS = 3 * 60 * 1000;

static QByteArray randomBytes(int count)
{
    QByteArray bytes(count, 0);
    for (char &b : bytes) b = char(QRandomGenerator::system()->bounded(256));
    return bytes;
}

// Every network this PC is on, except its own loopback.
static QList<QNetworkAddressEntry> localNetworks()
{
    QList<QNetworkAddressEntry> networks;
    const auto needed = QNetworkInterface::IsUp | QNetworkInterface::IsRunning;
    for (const QNetworkInterface &interface : QNetworkInterface::allInterfaces()) {
        if ((interface.flags() & needed) != needed || interface.flags() & QNetworkInterface::IsLoopBack) continue;
        for (const QNetworkAddressEntry &entry : interface.addressEntries())
            if (entry.ip().protocol() == QAbstractSocket::IPv4Protocol) networks << entry;
    }
    return networks;
}

bool WifiClient::isDirectAddress(const QHostAddress &address)
{
    // Android always uses this network for Wi-Fi Direct.
    return address.isInSubnet(QHostAddress("192.168.49.0"), 24);
}

WifiClient::WifiClient(quint16 port, QObject *parent)
    : QObject(parent), m_port(port)
#ifndef USE_RUST_WIFI
    , m_socket(new QTcpSocket(this)), m_probeSocket(new QUdpSocket(this)), m_retryTimer(new QTimer(this))
    , m_deadline(new QTimer(this)), m_linkTimer(new QTimer(this))
#endif
{
    directAddresses = [] {
        QList<QHostAddress> list;
        for (const QNetworkAddressEntry &entry : localNetworks())
            if (isDirectAddress(entry.ip())) return QList<QHostAddress>{QHostAddress("192.168.49.1")};
        return list;
    };
    probeAddresses = [] {
        QList<QHostAddress> list;
        for (const QNetworkAddressEntry &entry : localNetworks())
            if (!entry.broadcast().isNull()) list << entry.broadcast();
        return list;
    };

#ifdef USE_RUST_WIFI
    m_rust = ink_wifi_new(this, &WifiClient::wifiEventTrampoline,
                          &WifiClient::wifiDataTrampoline,
                          &WifiClient::wifiAddressesTrampoline);
#else
    m_probeSocket->setProxy(QNetworkProxy::NoProxy);
    connect(m_probeSocket, &QUdpSocket::readyRead, this, &WifiClient::onProbeAnswer);
    m_socket->setProxy(QNetworkProxy::NoProxy);
    m_retryTimer->setSingleShot(true);
    m_deadline->setSingleShot(true);

    connect(m_retryTimer, &QTimer::timeout, this, &WifiClient::tryConnect);
    connect(m_deadline,   &QTimer::timeout, this, &WifiClient::dropAndRetry);
    connect(m_linkTimer,  &QTimer::timeout, this, &WifiClient::checkLink);
    connect(m_socket, &QTcpSocket::readyRead, this, &WifiClient::onReadyRead);
    connect(m_socket, &QTcpSocket::connected, this, [this] {
        m_socket->setSocketOption(QAbstractSocket::LowDelayOption, 1);
        m_state = State::AwaitHello;
        m_deadline->start(DEADLINE_MS);
    });
    // Refused, unreachable and closed connections all end up here.
    connect(m_socket, &QTcpSocket::stateChanged, this, [this](QAbstractSocket::SocketState state) {
        if (state == QAbstractSocket::UnconnectedState) dropAndRetry();
    });
#endif
}

WifiClient::~WifiClient()
{
#ifdef USE_RUST_WIFI
    if (m_rust) {
        ink_wifi_free(m_rust);
        m_rust = nullptr;
    }
#endif
}

void WifiClient::start(const QString &password, const QHostAddress &knownAddress)
{
#ifdef USE_RUST_WIFI
    QMetaObject::invokeMethod(this, [this, password, knownAddress] {
        stop();
        if (!m_rust) return;
        const QByteArray pass = password.toUtf8();
        const uint32_t known = knownAddress.isNull() ? 0u : knownAddress.toIPv4Address();
        const uint64_t timeout = linkTimeoutMs > 0 ? uint64_t(linkTimeoutMs) : 3000;
        ink_wifi_start(m_rust, m_port, pass.constData(), known, timeout, onRawData != nullptr);
    });
#else
    QMetaObject::invokeMethod(this, [this, password, knownAddress] {
        stop();
        m_password = password;
        m_known = knownAddress;
        m_knownTried = false;
        m_queue.clear();
        m_answered.clear();
        m_rejectedBy.clear();
        m_emptyRounds = 0;
        m_versionMismatch = false;
        m_notFoundReported = false;
        m_searchTime.start();
        m_probeSocket->bind(QHostAddress(QHostAddress::AnyIPv4), 0);
        m_state = State::Waiting;
        tryConnect();
    });
#endif
}

void WifiClient::stop()
{
#ifdef USE_RUST_WIFI
    QMetaObject::invokeMethod(this, [this] {
        if (m_rust) ink_wifi_stop(m_rust);
    });
#else
    QMetaObject::invokeMethod(this, [this] {
        const bool wasStreaming = m_state == State::Streaming;
        m_state = State::Idle; // First, so that closing the socket doesn't trigger a retry
        m_status.clear();
        m_retryTimer->stop();
        m_deadline->stop();
        m_linkTimer->stop();
        m_probeSocket->close();
        m_socket->abort();
        if (wasStreaming) {
            if (onStreamEnded) onStreamEnded();
            emit disconnected();
        }
    });
#endif
}

#ifdef USE_RUST_WIFI
void WifiClient::wifiEventTrampoline(void *ctx, int event, const char *text)
{
    static_cast<WifiClient *>(ctx)->handleRustEvent(event, text);
}

void WifiClient::wifiDataTrampoline(void *ctx, const uint8_t *data, std::size_t len)
{
    static_cast<WifiClient *>(ctx)->handleRustData(data, len);
}

uint32_t WifiClient::wifiAddressesTrampoline(void *ctx, int kind, uint32_t *out, std::size_t cap)
{
    auto *self = static_cast<WifiClient *>(ctx);
    const QList<QHostAddress> list = kind == 0 ? self->directAddresses() : self->probeAddresses();
    std::size_t count = 0;
    for (const QHostAddress &address : list) {
        if (count >= cap) break;
        if (address.protocol() != QAbstractSocket::IPv4Protocol) continue;
        out[count++] = address.toIPv4Address();
    }
    return static_cast<uint32_t>(count);
}

void WifiClient::handleRustData(const uint8_t *data, std::size_t len)
{
    if (onRawData) {
        onRawData(reinterpret_cast<const char *>(data), len);
        return;
    }
    const QByteArray copy(reinterpret_cast<const char *>(data), static_cast<int>(len));
    QMetaObject::invokeMethod(this, [this, copy] {
        decoder.feed(copy.constData(), static_cast<std::size_t>(copy.size()));
    }, Qt::QueuedConnection);
}

void WifiClient::handleRustEvent(int event, const char *text)
{
    const QString message = QString::fromUtf8(text ? text : "");
    switch (event) {
    case 0: // status
        QMetaObject::invokeMethod(this, [this, message] {
            emit statusChanged(message);
        }, Qt::QueuedConnection);
        break;
    case 1: // connected
        QMetaObject::invokeMethod(this, [this, message] {
            decoder.reset();
            emit connected(message);
        }, Qt::QueuedConnection);
        break;
    case 2: // disconnected
        if (onStreamEnded) onStreamEnded();
        QMetaObject::invokeMethod(this, [this] {
            emit disconnected();
        }, Qt::QueuedConnection);
        break;
    case 3: // notFound
        QMetaObject::invokeMethod(this, [this] { emit notFound(); }, Qt::QueuedConnection);
        break;
    case 4: // passwordRejected
        QMetaObject::invokeMethod(this, [this] { emit passwordRejected(); }, Qt::QueuedConnection);
        break;
    case 5: { // losesTabletWhileDrawing(local IPv4)
        QMetaObject::invokeMethod(this, [this, message] {
            const QHostAddress local(message);
            QString name;
            for (const QNetworkInterface &interface : QNetworkInterface::allInterfaces())
                for (const QNetworkAddressEntry &entry : interface.addressEntries())
                    if (entry.ip() == local) name = interface.name();
            emit losesTabletWhileDrawing(name);
        }, Qt::QueuedConnection);
        break;
    }
    default:
        break;
    }
}
#endif

// One round of looking for the tablet. Runs every second until connected.
void WifiClient::tryConnect()
{
    if (m_state != State::Waiting) return;
    updateSearchStatus();
    sendProbe();

    if (m_queue.isEmpty()) {
        QList<QHostAddress> candidates = m_answered + directAddresses();
        // Once a tablet has refused the password, trying an address where
        // nothing answers over and over would only hide that from the user.
        if (!m_known.isNull() && (m_rejectedBy.isEmpty() || !m_knownTried)) {
            candidates << m_known;
            m_knownTried = true;
        }
        m_answered.clear();
        for (const QHostAddress &address : candidates)
            if (!m_queue.contains(address) && !m_rejectedBy.contains(address)) m_queue << address;
    }
    if (!m_queue.isEmpty()) {
        connectTo(m_queue.takeFirst(), false);
        return;
    }
    // There may be several tablets around, so a refusal only counts when no
    // other one shows up.
    if (!m_rejectedBy.isEmpty() && ++m_emptyRounds >= 2) {
        stop();
        emit passwordRejected();
        return;
    }
    m_retryTimer->start(RETRY_MS);
}

void WifiClient::connectTo(const QHostAddress &address, bool answered)
{
    m_retryTimer->stop();
    m_buffer.clear();
    m_target = address;
    m_targetAnswered = answered;
    m_state = State::Connecting;
    m_deadline->start(DEADLINE_MS);
    m_socket->connectToHost(address, m_port);
}

void WifiClient::sendProbe()
{
    m_probeToken = randomBytes(TOKEN_SIZE);
    for (const QHostAddress &address : probeAddresses())
        m_probeSocket->writeDatagram(MAGIC + VERSION + 'Q' + m_probeToken, address, m_port);
}

void WifiClient::onProbeAnswer()
{
    while (m_probeSocket->hasPendingDatagrams()) {
        const QNetworkDatagram datagram = m_probeSocket->receiveDatagram();
        const QByteArray data = datagram.data();
        const QHostAddress sender = datagram.senderAddress();
        // The version is checked after connecting, where the user gets told.
        if (data.size() != PROBE_SIZE || !data.startsWith(MAGIC) || data.at(MAGIC.size() + 1) != 'A'
            || data.right(TOKEN_SIZE) != m_probeToken || m_rejectedBy.contains(sender)) continue;

        const bool stillTrying = m_state == State::Connecting || m_state == State::AwaitHello;
        if (stillTrying && !m_targetAnswered && m_target != sender) {
            // Stop waiting for an address that may be out of date.
            m_state = State::Waiting;
            m_socket->abort();
        }
        if (m_state == State::Waiting) connectTo(sender, true);
        else if (m_target != sender && !m_answered.contains(sender)) m_answered << sender;
    }
}

void WifiClient::updateSearchStatus()
{
    if (m_versionMismatch) return; // Leave that message up
    if (!directAddresses().isEmpty()) {
        setStatus("WiFi: Joined the tablet's network. Waiting for StylusBridge on the tablet.");
    } else if (m_searchTime.elapsed() < NOT_FOUND_MS) {
        setStatus("WiFi: Looking for the tablet...");
    } else {
        setStatus("WiFi: Can't find the tablet. Home WiFi: enter the address it shows. "
                  "WiFi Direct: join the network it shows in this PC's WiFi settings.");
        if (!m_notFoundReported) emit notFound();
        m_notFoundReported = true;
    }
}

void WifiClient::dropAndRetry()
{
    if (m_state == State::Idle || m_state == State::Waiting) return;
    const bool wasStreaming = m_state == State::Streaming;
    m_state = State::Waiting; // First: abort() reports a state change right away
    m_deadline->stop();
    m_linkTimer->stop();
    m_socket->abort();
    m_retryTimer->start(RETRY_MS);
    if (wasStreaming) {
        if (onStreamEnded) onStreamEnded();
        m_status.clear();
        m_searchTime.start();
        emit disconnected();
    }
}

void WifiClient::onReadyRead()
{
    if (m_state != State::Streaming) {
        m_buffer += m_socket->readAll();
        if (m_state == State::AwaitHello && !handleHello()) return;
        if (m_state == State::AwaitResult && !handleResult()) return;
        if (m_state != State::Streaming) return;
        decoder.feed(m_buffer.constData(), m_buffer.size());
        m_buffer.clear();
        return;
    }
    m_lastData.start();
    const QByteArray data = m_socket->readAll();
    if (onRawData) {
        onRawData(data.constData(), static_cast<std::size_t>(data.size()));
        m_lastPen.start(); // Any streaming data means the user may be drawing
    } else {
        const unsigned before = decoder.eventCount();
        decoder.feed(data.constData(), data.size());
        if (decoder.eventCount() != before) m_lastPen.start();
    }
}

// Both return true once their message has arrived and is valid.
bool WifiClient::handleHello()
{
    if (m_buffer.size() < HELLO_SIZE) return false;
    if (!m_buffer.startsWith(MAGIC)) {
        dropAndRetry(); // Some other service
        return false;
    }
    if (m_buffer.at(MAGIC.size()) != VERSION) {
        m_versionMismatch = true;
        setStatus("WiFi: The tablet runs a different version of StylusBridge. Update both apps.");
        dropAndRetry();
        return false;
    }
    m_tabletNonce = m_buffer.mid(MAGIC.size() + 1, NONCE_SIZE);
    m_buffer.remove(0, HELLO_SIZE);

    m_versionMismatch = false;
    m_pcNonce = randomBytes(NONCE_SIZE);

    m_socket->write(MAGIC + VERSION + m_pcNonce + proof(m_password, "pc", m_tabletNonce, m_pcNonce));
    m_state = State::AwaitResult;
    return true;
}

bool WifiClient::handleResult()
{
    if (m_buffer.size() < RESULT_SIZE) return false;
    if (m_buffer.at(0) != 1) {
        m_rejectedBy << m_target;
        m_emptyRounds = 0;
        dropAndRetry();
        return false;
    }
    // The tablet has to prove itself too, or any host at this address could
    // move the pointer.
    if (m_buffer.mid(1, MAC_SIZE) != proof(m_password, "tablet", m_tabletNonce, m_pcNonce)) {
        qWarning() << "[WiFi] Host at the tablet's address does not know the password.";
        dropAndRetry();
        return false;
    }
    m_buffer.remove(0, RESULT_SIZE);
    m_deadline->stop();
    m_state = State::Streaming;
    decoder.reset();
    m_lastData.start();
    m_lastPen.invalidate();
    m_linkTimer->start(KEEPALIVE_MS);
    m_known = m_target; // Finds it again even where broadcasts are blocked
    m_queue.clear();
    m_rejectedBy.clear();
    m_notFoundReported = false;
    emit connected(m_target.toString());
    return true;
}

void WifiClient::checkLink()
{
    if (m_lastData.elapsed() > linkTimeoutMs) {
        noteSilence();
        qDebug() << "[WiFi] Tablet went silent, reconnecting.";
        dropAndRetry();
        return;
    }
    m_socket->write("\0", 1);
}

void WifiClient::noteSilence()
{
    const bool drawing = m_lastPen.isValid() && m_lastPen.elapsed() - m_lastData.elapsed() < DRAWING_MS;
    if (!drawing || isDirectAddress(m_target)) return;

    if (!m_firstSilence.isValid() || m_firstSilence.hasExpired(PATTERN_MS)) {
        m_firstSilence.start();
        return;
    }
    m_firstSilence.invalidate();
    QString name;
    for (const QNetworkInterface &interface : QNetworkInterface::allInterfaces())
        for (const QNetworkAddressEntry &entry : interface.addressEntries())
            if (entry.ip() == m_socket->localAddress()) name = interface.name();
    emit losesTabletWhileDrawing(name);
}

void WifiClient::setStatus(const QString &message)
{
    if (m_status == message) return;
    m_status = message;
    emit statusChanged(message);
}

QByteArray WifiClient::proof(const QString &password, const QByteArray &role,
                                   const QByteArray &tabletNonce, const QByteArray &pcNonce)
{
    return QMessageAuthenticationCode::hash(role + tabletNonce + pcNonce, password.toUtf8(),
                                            QCryptographicHash::Sha256);
}
