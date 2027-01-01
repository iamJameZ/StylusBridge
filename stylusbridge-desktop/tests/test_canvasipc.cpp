#include <QtTest>
#include <QDir>
#include <QFile>
#include <QLocalSocket>
#include <QSignalSpy>
#include <QTemporaryDir>
#include "canvasipc.h"
#include "canvaslauncher.h"

class TestCanvasIpc : public QObject
{
    Q_OBJECT
private slots:
    void protocolEncoding();
    void clientHandshakeAndSamples();
    void statusMessagesFromCompanion();
    void backpressureDropsInsteadOfGrowing();
    void launcherRequiresExecutable();
    void launcherRepeatedStartStop();
    void launcherReportsCleanExit();
};

static InkPenSample sample(qint32 x, qint32 y, float pressure, quint8 tool, bool touching)
{
    InkPenSample s{};
    s.x = x;
    s.y = y;
    s.pressure = pressure;
    s.tilt_x = 7;
    s.tilt_y = -9;
    s.tool = tool;
    s.touching = touching ? 1 : 0;
    s.button_pressed = 0;
    s.hovering = 1;
    s.timestamp_ns = 0x0102030405060708ULL;
    return s;
}

static QByteArray readAtLeast(QLocalSocket &socket, int n)
{
    QByteArray out;
    QTest::qWaitFor([&] {
        out.append(socket.readAll());
        return out.size() >= n;
    }, 3000);
    return out;
}

void TestCanvasIpc::protocolEncoding()
{
    static_assert(sizeof(InkPenSample) == 32);
    static_assert(offsetof(InkPenSample, timestamp_ns) == 24);
    QCOMPARE(CanvasProtocol::encodeHello(), QByteArray("SBCS\x01\x00", 6));
    QCOMPARE(CanvasProtocol::encodeToolCommand(CanvasProtocol::ToolEraser), QByteArray("\x02\x02", 2));
    QCOMPARE(CanvasProtocol::encodeStatus(CanvasProtocol::StatusReady), QByteArray("\x03\x01", 2));
    QCOMPARE(CanvasProtocol::encodeHoverConfig(2, true), QByteArray("\x04\x02\x01", 3));
    QCOMPARE(CanvasProtocol::encodeHoverConfig(3, false), QByteArray("\x04\x03\x00", 3));

    const InkPenSample s = sample(0x01020304, -2, 0.5f, 2, true);
    const QByteArray bytes = CanvasProtocol::encodePenSample(s);
    QCOMPARE(bytes.size(), 33);
    QCOMPARE(static_cast<quint8>(bytes[0]), CanvasProtocol::TypePenSample);
    QCOMPARE(bytes.mid(1, 4), QByteArray("\x04\x03\x02\x01", 4));
    QCOMPARE(bytes.mid(5, 4), QByteArray("\xfe\xff\xff\xff", 4));
    QCOMPARE(bytes.mid(9, 4), QByteArray("\x00\x00\x00\x3f", 4));
    QCOMPARE(bytes.mid(13, 4), QByteArray("\x07\x00\x00\x00", 4));
    QCOMPARE(bytes.mid(17, 4), QByteArray("\xf7\xff\xff\xff", 4));
    QCOMPARE(static_cast<quint8>(bytes[21]), 2);
    QCOMPARE(static_cast<quint8>(bytes[22]), 1);
    QCOMPARE(static_cast<quint8>(bytes[23]), 0);
    QCOMPARE(static_cast<quint8>(bytes[24]), 1);
    QCOMPARE(bytes.mid(25, 8), QByteArray("\x08\x07\x06\x05\x04\x03\x02\x01", 8));
}

void TestCanvasIpc::clientHandshakeAndSamples()
{
    QTemporaryDir dir;
    QVERIFY(dir.isValid());
    const QString path = dir.filePath("canvas.sock");

    CanvasIpc ipc;
    ipc.setHoverConfig(1, true);
    QString error;
    QVERIFY2(ipc.listen(path, &error), qPrintable(error));
    QVERIFY(QFile::exists(path));

    QSignalSpy connectedSpy(&ipc, &CanvasIpc::clientConnected);
    QLocalSocket client;
    client.connectToServer(path);
    QVERIFY(client.waitForConnected(3000));
    QTRY_COMPARE(connectedSpy.count(), 1);

    QByteArray hello = readAtLeast(client, 9);
    QCOMPARE(hello, QByteArray("SBCS\x01\x00\x04\x01\x01", 9));

    ipc.pushSample(sample(1234, 5678, 0.75f, 1, true));
    QByteArray first = readAtLeast(client, 35);
    QCOMPARE(first.size(), 35);
    QCOMPARE(static_cast<quint8>(first[0]), CanvasProtocol::TypeToolCommand);
    QCOMPARE(static_cast<quint8>(first[1]), CanvasProtocol::ToolPen);
    QCOMPARE(static_cast<quint8>(first[2]), CanvasProtocol::TypePenSample);
    QCOMPARE(static_cast<quint8>(first[23]), 1); // tool (2-byte command + 21-byte sample offset)
    QCOMPARE(static_cast<quint8>(first[24]), 1); // touching

    ipc.pushSample(sample(1235, 5679, 0.0f, 1, false));
    QByteArray second = readAtLeast(client, 35);
    QCOMPARE(second.size(), 35);
    QCOMPARE(static_cast<quint8>(second[0]), CanvasProtocol::TypePenSample);
    QCOMPARE(static_cast<quint8>(second[1]), 0xd3); // x=1235 low byte
    QCOMPARE(static_cast<quint8>(second[33]), CanvasProtocol::TypeToolCommand);
    QCOMPARE(static_cast<quint8>(second[34]), CanvasProtocol::ToolRestore);

    ipc.setHoverConfig(3, false);
    QCOMPARE(readAtLeast(client, 3), QByteArray("\x04\x03\x00", 3));

    ipc.closeServer();
    QVERIFY(!QFile::exists(path));
}

void TestCanvasIpc::statusMessagesFromCompanion()
{
    QTemporaryDir dir;
    CanvasIpc ipc;
    QVERIFY(ipc.listen(dir.filePath("status.sock")));
    QLocalSocket client;
    QSignalSpy statusSpy(&ipc, &CanvasIpc::statusChanged);
    client.connectToServer(dir.filePath("status.sock"));
    QVERIFY(client.waitForConnected(3000));
    QCOMPARE(readAtLeast(client, 9).size(), 9); // Hello + HoverConfig
    client.write(CanvasProtocol::encodeStatus(CanvasProtocol::StatusReady));
    client.write(CanvasProtocol::encodeStatus(CanvasProtocol::StatusActive));
    QVERIFY(client.waitForBytesWritten(3000));
    QTRY_COMPARE(statusSpy.count(), 2);
    QCOMPARE(statusSpy.at(0).at(0).toUInt(), 1u);
    QCOMPARE(statusSpy.at(1).at(0).toUInt(), 2u);
}

void TestCanvasIpc::backpressureDropsInsteadOfGrowing()
{
    QTemporaryDir dir;
    CanvasIpc ipc;
    QVERIFY(ipc.listen(dir.filePath("drop.sock")));
    QLocalSocket client;
    QSignalSpy connectedSpy(&ipc, &CanvasIpc::clientConnected);
    client.connectToServer(dir.filePath("drop.sock"));
    QVERIFY(client.waitForConnected(3000));
    QTRY_COMPARE(connectedSpy.count(), 1);
    QByteArray hello = readAtLeast(client, 9);
    QCOMPARE(hello.size(), 9);

    // Push more than the ring can hold in one turn of the event loop.
    for (int i = 0; i < static_cast<int>(CanvasIpc::RingSize) + 100; ++i) {
        ipc.pushSample(sample(i, i, 0.5f, 1, true));
    }
    QTRY_VERIFY(ipc.droppedSamples() > 0);
    QCOMPARE(ipc.droppedSamples(), quint64(100));
}

void TestCanvasIpc::launcherRequiresExecutable()
{
    CanvasLauncher launcher;
    qunsetenv("STYLUSBridge_CANVAS_BINARY");
    qputenv("STYLUSBridge_CANVAS_BINARY", "/nonexistent/excalidraw-rs");
    QCOMPARE(launcher.executablePath(), QString());
    QString error;
    QVERIFY(!launcher.start("/tmp/stylusbridge-test.sock", QString(), &error));
    QVERIFY(!error.isEmpty());
    QVERIFY(!launcher.isRunning());
    qunsetenv("STYLUSBridge_CANVAS_BINARY");
}

static QString writeScript(const QTemporaryDir &dir, const QString &name, const QString &body)
{
    const QString path = dir.filePath(name);
    QFile file(path);
    if (!file.open(QIODevice::WriteOnly | QIODevice::Truncate)) return QString();
    file.write("#!/bin/sh\n");
    file.write(body.toUtf8());
    file.write("\n");
    file.close();
    file.setPermissions(QFileDevice::ReadOwner | QFileDevice::WriteOwner | QFileDevice::ExeOwner);
    return path;
}

void TestCanvasIpc::launcherRepeatedStartStop()
{
    QTemporaryDir dir;
    QVERIFY(dir.isValid());
    const QString script = writeScript(dir, "fake-canvas", "exec sleep 5");
    QVERIFY(!script.isEmpty());
    qputenv("STYLUSBridge_CANVAS_BINARY", script.toUtf8());

    CanvasLauncher launcher;
    const QString sock = dir.filePath("stress.sock");
    for (int i = 0; i < 50; ++i) {
        QString error;
        QVERIFY2(launcher.start(sock, QString(), &error), qPrintable(error));
        QVERIFY(launcher.isRunning());
        launcher.stop();
        QVERIFY(!launcher.isRunning());
    }
    qunsetenv("STYLUSBridge_CANVAS_BINARY");
}

void TestCanvasIpc::launcherReportsCleanExit()
{
    QTemporaryDir dir;
    QVERIFY(dir.isValid());
    const QString script = writeScript(dir, "exit-canvas", "exit 0");
    QVERIFY(!script.isEmpty());
    qputenv("STYLUSBridge_CANVAS_BINARY", script.toUtf8());

    CanvasLauncher launcher;
    QSignalSpy runningSpy(&launcher, &CanvasLauncher::runningChanged);
    QString error;
    QVERIFY2(launcher.start(dir.filePath("exit.sock"), QString(), &error), qPrintable(error));
    QTRY_VERIFY(!launcher.isRunning());
    QCOMPARE(launcher.lastError(), QString());
    QVERIFY(runningSpy.count() >= 2); // start + finished
    qunsetenv("STYLUSBridge_CANVAS_BINARY");
}

QTEST_MAIN(TestCanvasIpc)
#include "test_canvasipc.moc"
