using OmniCore.Abstractions;
using OmniCore.Context;
using OmniCore.Domain;
using OmniCore.Engine;
using OmniCore.Host;
using OmniCore.Infrastructure;
using OmniCore.Protocol;
using OmniCore.Security;

namespace OmniCore.Tests;

public sealed class ConversationLifecycleTests
{
    private sealed class Paths(string root) : IPlatformPaths
    {
        public string DataDirectory => Path.Combine(root, "data");
        public string UserDatabasePath => Path.Combine(DataDirectory, "user.db");
        public string ConfigDirectory => Path.Combine(root, "config");
        public string WorkspaceDirectory(string workspaceId) => Path.Combine(DataDirectory, "workspaces", workspaceId);
    }
    private static CommandAck Command(OmniServer server, string command, string? session = null) => server.SendUserAction(
        WireEnvelope.Command(Ids.NewV7(), "{" + JsonObj.Field("cmd", command)
            + (session is null ? "" : "," + JsonObj.Field("sessionId", session)) + "}"), CancellationToken.None);

    [Fact]
    public void New_and_resume_keep_distinct_durable_sessions_without_inventing_user_input()
    {
        var store = new InMemoryEventStore(); var codecs = EventCodecs.Create();
        var server = new OmniServer(store, codecs, new InMemoryAuditSink(), platformPathsFactory:
            () => new Paths(Path.Combine(Path.GetTempPath(), "omni-session-config-" + Guid.NewGuid().ToString("N"))));
        Assert.Equal("error", server.Send(WireEnvelope.Command(Ids.NewV7(), "{\"cmd\":\"conversation.new\"}"), CancellationToken.None).Status);
        Assert.Null(server.LastSessionId());
        Assert.Equal("ok", Command(server, "conversation.new").Status);
        var first = server.LastSessionId()!;
        Assert.Null(server.LastRunId());
        Assert.DoesNotContain(store.ReadFrom(first, 1), evt => codecs.Decode(evt) is UserInputReceived);
        Assert.Equal("ok", Command(server, "conversation.new").Status);
        var second = server.LastSessionId()!; Assert.NotEqual(first, second);
        Assert.Equal(2, ConversationJson.Decode(server.Query("conversations", CancellationToken.None)!.Json)!.Conversations.Count);
        Assert.Equal("ok", Command(server, "conversation.resume", first.ToString()).Status);
        Assert.Equal(first, server.LastSessionId());
        Assert.Equal("error", Command(server, "conversation.resume", SessionId.New().ToString()).Status);
        Assert.Equal(first, server.LastSessionId());
    }

    [Fact]
    public void Empty_session_and_selection_survive_SQLite_close_and_reopen()
    {
        var root = Path.Combine(Path.GetTempPath(), "omni-session-sqlite-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root); var journal = Path.Combine(root, "journal.db"); var pointer = Path.Combine(root, "last-run");
        var codecs = EventCodecs.Create(); SessionId first; SessionId second;
        OmniServer Open(SqliteEventStore store) => new(store, codecs, new InMemoryAuditSink(), pointer,
            artifacts: new FileArtifactStore(root), platformPathsFactory: () => new Paths(root));
        try
        {
            using (var store = new SqliteEventStore(journal))
            {
                var server = Open(store);
                Assert.Equal("ok", Command(server, "conversation.new").Status); first = server.LastSessionId()!;
                Microsoft.Data.Sqlite.SqliteConnection.ClearPool((Microsoft.Data.Sqlite.SqliteConnection)store.Connection);
            }
            using (var store = new SqliteEventStore(journal))
            {
                var server = Open(store); Assert.Equal(first, server.LastSessionId()); Assert.Null(server.LastRunId());
                Assert.Equal("ok", Command(server, "conversation.new").Status); second = server.LastSessionId()!;
                Microsoft.Data.Sqlite.SqliteConnection.ClearPool((Microsoft.Data.Sqlite.SqliteConnection)store.Connection);
            }
            using (var store = new SqliteEventStore(journal))
            {
                var server = Open(store); Assert.Equal(second, server.LastSessionId());
                Assert.Equal(2, ConversationJson.Decode(server.Query("conversations", CancellationToken.None)!.Json)!.Conversations.Count);
                Assert.Equal("ok", Command(server, "conversation.resume", first.ToString()).Status);
                Microsoft.Data.Sqlite.SqliteConnection.ClearPool((Microsoft.Data.Sqlite.SqliteConnection)store.Connection);
            }
            using (var store = new SqliteEventStore(journal))
            {
                Assert.Equal(first, Open(store).LastSessionId());
                Microsoft.Data.Sqlite.SqliteConnection.ClearPool((Microsoft.Data.Sqlite.SqliteConnection)store.Connection);
            }
        }
        finally { Directory.Delete(root, recursive: true); }
    }

    [Theory]
    [InlineData("new", true)]
    [InlineData("resume", true)]
    [InlineData("current", false)]
    [InlineData("preowned", false)]
    public void Failed_selection_releases_only_a_new_destination_lease(string selection, bool destinationReleased)
    {
        var root = Path.Combine(Path.GetTempPath(), "omni-conversation-rollback-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        var journal = Path.Combine(root, "journal.db");
        var pointer = Path.Combine(root, "last-session");
        var codecs = EventCodecs.Create();
        try
        {
            using var store = new SqliteEventStore(journal);
            try
            {
                var server = new OmniServer(store, codecs, new InMemoryAuditSink(), pointer,
                    artifacts: new FileArtifactStore(root), platformPathsFactory: () => new Paths(root));
                Assert.Equal("ok", Command(server, "conversation.new").Status);
                var previous = server.LastSessionId()!;
                Assert.Equal("ok", Command(server, "conversation.new").Status);
                var destination = server.LastSessionId()!;
                Assert.Equal("ok", Command(server, "conversation.resume", previous.ToString()).Status);
                if (selection == "current") destination = previous;
                if (selection == "preowned") Assert.True(store.AcquireSessionWriterLease(destination));

                var before = store.ReadEvents(EventType.Of("session.created"))
                    .Select(codecs.Decode).OfType<SessionCreated>().Select(created => created.SessionId).ToHashSet();
                // An existing directory at the pointer path makes the atomic File.Move fail
                // after the destination lease has been acquired, on every supported platform.
                File.Delete(pointer);
                Directory.CreateDirectory(pointer);
                var ack = Command(server, selection == "new" ? "conversation.new" : "conversation.resume",
                    selection == "new" ? null : destination.ToString());
                Assert.Equal("error", ack.Status);
                Assert.Equal(previous, server.LastSessionId());
                var after = store.ReadEvents(EventType.Of("session.created"))
                    .Select(codecs.Decode).OfType<SessionCreated>().Select(created => created.SessionId).ToHashSet();
                Assert.True(before.IsSubsetOf(after));
                if (selection == "new") destination = Assert.Single(after.Except(before));

                using var contender = new SqliteEventStore(journal);
                try
                {
                    if (destinationReleased) Assert.True(contender.AcquireSessionWriterLease(destination));
                    else Assert.Throws<SessionWriterLeaseUnavailableException>(() => contender.AcquireSessionWriterLease(destination));
                    Assert.Throws<SessionWriterLeaseUnavailableException>(() => contender.AcquireSessionWriterLease(previous));
                }
                finally { Microsoft.Data.Sqlite.SqliteConnection.ClearPool((Microsoft.Data.Sqlite.SqliteConnection)contender.Connection); }
            }
            finally { Microsoft.Data.Sqlite.SqliteConnection.ClearPool((Microsoft.Data.Sqlite.SqliteConnection)store.Connection); }
        }
        finally { Directory.Delete(root, recursive: true); }
    }

    [Fact]
    public void Compacting_still_rejects_an_unfinished_turn_without_rewriting_it()
    {
        WithHistory((server, store, codecs, artifacts, opened, turn, requests) =>
        {
            Assert.Equal("ok", Command(server, "conversation.resume", opened.SessionId.ToString()).Status);
            using var execution = ExecutionScope.Begin(new(opened.RunId, opened.RootTask, opened.RootLane));
            new EventStream(store, codecs, opened.SessionId).Append(new TurnStarted(TurnId.New(), opened.RootLane));
            var sequence = store.CurrentSequence(opened.SessionId);
            Assert.Equal("busy", Command(server, "conversation.compact").Status);
            Assert.Equal(opened.SessionId, server.LastSessionId()); Assert.Equal(sequence, store.CurrentSequence(opened.SessionId));
        });
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void Recovered_turn_can_be_left_and_resumed_without_closing_or_replaying_it(bool modelStepOpen)
    {
        WithHistory((server, store, codecs, artifacts, opened, turn, requests) =>
        {
            Assert.Equal("ok", Command(server, "conversation.new").Status);
            var other = server.LastSessionId()!;
            Assert.Equal("ok", Command(server, "conversation.resume", opened.SessionId.ToString()).Status);
            var pending = TurnId.New();
            using (ExecutionScope.Begin(new(opened.RunId, opened.RootTask, opened.RootLane)))
            {
                var stream = new EventStream(store, codecs, opened.SessionId);
                stream.Append(new TurnStarted(pending, opened.RootLane));
                if (modelStepOpen) stream.Append(new ModelStepStarted(pending, 0, "scripted", 600,
                    "Direct", null, null, null));
            }
            var sequence = store.CurrentSequence(opened.SessionId);
            Assert.Equal("ok", Command(server, "conversation.resume", other.ToString()).Status);
            Assert.Equal(other, server.LastSessionId());
            Assert.Equal(sequence, store.CurrentSequence(opened.SessionId));
            Assert.Equal("ok", Command(server, "conversation.resume", opened.SessionId.ToString()).Status);
            Assert.Equal("ok", Command(server, "conversation.new").Status);
            Assert.NotEqual(opened.SessionId, server.LastSessionId());
            Assert.Equal(sequence, store.CurrentSequence(opened.SessionId));
            Assert.Empty(requests);
            Assert.DoesNotContain(store.ReadFrom(opened.SessionId, 1).Select(codecs.Decode),
                item => item is TurnCompleted completed && completed.TurnId == pending
                    || item is TurnAbandoned abandoned && abandoned.TurnId == pending);
        });
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void Actual_execution_blocks_navigation_and_releases_it_after_success_or_failure(bool fail)
    {
        WithHistory((server, store, codecs, artifacts, opened, turn, requests) =>
        {
            Assert.Equal("ok", Command(server, "conversation.resume", opened.SessionId.ToString()).Status);
            using var entered = new ManualResetEventSlim();
            using var release = new ManualResetEventSlim();
            var execution = System.Threading.Tasks.Task.Run(() => server.ExecuteExplorerTurn(opened.SessionId, opened.RunId, token =>
            {
                entered.Set();
                Assert.True(release.Wait(TimeSpan.FromSeconds(20), token));
                if (fail)
                {
                    using var scope = ExecutionScope.Begin(new(opened.RunId, opened.RootTask, opened.RootLane));
                    new EventStream(store, codecs, opened.SessionId).Append(new TurnStarted(TurnId.New(), opened.RootLane));
                    throw new InvalidOperationException("bounded execution failure");
                }
                return turn.Ask("answer", "Answer directly.", opened.SessionId, opened.RunId,
                    opened.RootLane, "", token);
            }, CancellationToken.None));
            try
            {
                Assert.True(entered.Wait(TimeSpan.FromSeconds(20)));
                var sequence = store.CurrentSequence(opened.SessionId);
                Assert.Equal("busy", Command(server, "conversation.new").Status);
                Assert.Equal("busy", Command(server, "conversation.resume", opened.SessionId.ToString()).Status);
                Assert.Equal("busy", Command(server, "conversation.compact").Status);
                Assert.Equal(sequence, store.CurrentSequence(opened.SessionId));
            }
            finally { release.Set(); }
            var result = execution.GetAwaiter().GetResult();
            if (fail) Assert.NotNull(result.Failure);
            else Assert.Equal(StopReason.EndTurn, result.Result!.StopReason);
            var finishedSequence = store.CurrentSequence(opened.SessionId);
            Assert.Equal("ok", Command(server, "conversation.new").Status);
            Assert.Equal(finishedSequence, store.CurrentSequence(opened.SessionId));
        });
    }

    [Fact]
    public void Recovered_navigation_does_not_take_another_Hosts_writer_and_works_after_it_exits()
    {
        var root = Path.Combine(Path.GetTempPath(), "omni-conversation-recovery-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        var journal = Path.Combine(root, "journal.db");
        var pointer = Path.Combine(root, "last-run");
        var codecs = EventCodecs.Create();
        OmniServer Open(SqliteEventStore store) => new(store, codecs, new InMemoryAuditSink(), pointer,
            artifacts: new FileArtifactStore(root), platformPathsFactory: () => new Paths(root));
        try
        {
            using var observerStore = new SqliteEventStore(journal);
            SessionId original;
            long sequence;
            OmniServer observer;
            using (var writerStore = new SqliteEventStore(journal))
            {
                var writer = Open(writerStore);
                Assert.Equal("ok", Command(writer, "conversation.new").Status);
                original = writer.LastSessionId()!;
                var run = TestRun.Open(writerStore, original);
                Assert.Equal("ok", Command(writer, "conversation.resume", original.ToString()).Status);
                using (ExecutionScope.Begin(new(run.RunId, run.RootTask, run.RootLane)))
                    new EventStream(writerStore, codecs, original).Append(new TurnStarted(TurnId.New(), run.RootLane));
                sequence = writerStore.CurrentSequence(original);
                observer = Open(observerStore);
                var rejected = Command(observer, "conversation.new");
                Assert.Equal("busy", rejected.Status);
                Assert.Equal("session_writer_owned", rejected.Error);
                Assert.Equal(original, observer.LastSessionId());
                Assert.Equal(sequence, writerStore.CurrentSequence(original));
            }
            Assert.Equal("ok", Command(observer, "conversation.new").Status);
            Assert.NotEqual(original, observer.LastSessionId());
            Assert.Equal(sequence, observerStore.CurrentSequence(original));
            Assert.Equal("ok", Command(observer, "conversation.resume", original.ToString()).Status);
            Assert.Equal(original, observer.LastSessionId());
            Assert.Equal(sequence, observerStore.CurrentSequence(original));
        }
        finally
        {
            Microsoft.Data.Sqlite.SqliteConnection.ClearAllPools();
            Directory.Delete(root, recursive: true);
        }
    }

    [Theory]
    [InlineData(949, 1000, false)]
    [InlineData(950, 1000, true)]
    [InlineData(951, 1000, true)]
    [InlineData(95, 101, false)]
    [InlineData(96, 101, true)]
    [InlineData(1, 0, false)]
    [InlineData(long.MaxValue, long.MaxValue, true)]
    public void Auto_compaction_threshold_is_95_percent_with_safe_integer_rounding(long tokens, long budget, bool expected)
        => Assert.Equal(expected, ContextCompaction.ShouldCompactAtCapacity(tokens, budget));

    [Theory]
    [InlineData(8192, 8192, 2048, 6144)]
    [InlineData(4096, 8192, 2048, 4096)]
    [InlineData(8192, 8192, 8192, 0)]
    public void Input_budget_reserves_the_declared_output_window(long configured, long capacity, long output, long expected)
        => Assert.Equal(expected, ContextCompaction.EffectiveInputBudget(configured, capacity, output));

    [Fact]
    public void Token_pressure_compacts_before_dispatch_even_below_the_message_count_cadence()
    {
        WithHistory((server, store, codecs, artifacts, opened, turn, requests) =>
        {
            for (var index = 0; index < 10; index++)
                Assert.Equal(StopReason.EndTurn, turn.Ask("question-" + index + " " + string.Join(' ', Enumerable.Repeat("word", 65)),
                    "Follow the task.", opened.SessionId, opened.RunId, opened.RootLane, "Current working state", CancellationToken.None).StopReason);
            Assert.Contains(store.ReadFrom(opened.SessionId, 1), evt => codecs.Decode(evt) is ContextCheckpointRecorded);
            Assert.Equal(10, requests.Count);
            Assert.Contains("Current working state", requests[^1].Instructions);
        });
    }

    [Fact]
    public void Manual_compaction_keeps_imported_checkpoint_history_and_first_native_request()
    {
        WithHistory((server, store, codecs, artifacts, opened, turn, requests) =>
        {
            var source = SessionId.New();
            new EventStream(store, codecs, opened.SessionId).Append(new ConversationHistoryImported("source-workspace",
                source.ToString(), 5, source + "-5-after-turn", [new("user", "seed-user-ñ"), new("assistant", "seed-answer-á")], null));
            for (var index = 0; index < 8; index++)
                turn.Ask("question-" + index, "Follow the task.", opened.SessionId, opened.RunId, opened.RootLane, "state", CancellationToken.None);
            Assert.Equal("ok", Command(server, "conversation.resume", opened.SessionId.ToString()).Status);
            Assert.Equal("ok", Command(server, "conversation.compact").Status);
            turn.Ask("continue-after-compaction", "Follow the task.", opened.SessionId, opened.RunId, opened.RootLane, "state", CancellationToken.None);
            Assert.DoesNotContain("seed-answer-á", requests[^1].Instructions);
            Assert.Contains(requests[^1].Messages.SelectMany(message => message.Content).OfType<TextBlock>(), block => block.Text.Contains("seed-answer-á", StringComparison.Ordinal));
            Assert.Contains(requests[^1].Messages, message => message.Content.OfType<TextBlock>().Any(text => text.Text == "seed-user-ñ"));
            Assert.Contains(requests[^1].Messages, message => message.Content.OfType<TextBlock>().Any(text => text.Text == "question-0"));
        });
    }

    [Fact]
    public void Manual_compaction_preserves_journal_and_is_consumed_on_next_turn_and_next_run()
    {
        WithHistory((server, store, codecs, artifacts, opened, turn, requests) =>
        {
            for (var index = 0; index < 8; index++)
                turn.Ask("question-" + index, "Follow the task.", opened.SessionId, opened.RunId, opened.RootLane, "state", CancellationToken.None);
            Assert.Equal("ok", Command(server, "conversation.resume", opened.SessionId.ToString()).Status);
            var before = store.ReadFrom(opened.SessionId, 1).ToArray();
            var count = requests.Count;
            var ack = Command(server, "conversation.compact");
            Assert.Equal("ok", ack.Status); Assert.Equal(RuntimeCommandOutcomeKind.Accepted, ack.Outcome?.Kind);
            Assert.Equal(count, requests.Count); // manual extraction never dispatches an unrequested model call
            var after = store.ReadFrom(opened.SessionId, 1);
            Assert.Equal(before.Select(evt => evt.PayloadJson), after.Take(before.Length).Select(evt => evt.PayloadJson));
            var checkpoint = after.Select(codecs.Decode).OfType<ContextCheckpointRecorded>().Last();
            Assert.Equal("manual-session-v1", checkpoint.MetaModelFingerprint);
            Assert.Contains("question-1", artifacts.GetText(checkpoint.CheckpointArtifact.Hash));
            Assert.Equal(StopReason.EndTurn, turn.Ask("after-compaction", "Follow the task.", opened.SessionId, opened.RunId, opened.RootLane, "state", CancellationToken.None).StopReason);
            Assert.DoesNotContain("question-1", requests[^1].Instructions);
            Assert.Contains(requests[^1].Messages.SelectMany(message => message.Content).OfType<TextBlock>(), block => block.Text.Contains("question-1", StringComparison.Ordinal));
            Assert.DoesNotContain(requests[^1].Messages, message => message.Content.OfType<TextBlock>().Any(text => text.Text == "question-1"));
            var next = TestRun.Open(store, opened.SessionId);
            Assert.Equal(StopReason.EndTurn, turn.Ask("another-run", "Follow the task.", opened.SessionId, next.RunId, next.RootLane, "new state", CancellationToken.None).StopReason);
            Assert.DoesNotContain("question-1", requests[^1].Instructions);
            Assert.Contains(requests[^1].Messages.SelectMany(message => message.Content).OfType<TextBlock>(), block => block.Text.Contains("question-1", StringComparison.Ordinal));
            Assert.Contains(requests[^1].Messages, message => message.Content.OfType<TextBlock>().Any(text => text.Text == "question-0"));
        });
    }

    [Fact]
    public void Manual_checkpoint_keeps_old_tool_failures_and_applied_user_corrections()
    {
        WithHistory((server, store, codecs, artifacts, opened, turn, requests) =>
        {
            for (var index = 0; index < 8; index++)
            {
                turn.Ask("question-" + index, "Follow the task.", opened.SessionId, opened.RunId, opened.RootLane, "state", CancellationToken.None);
                if (index != 1) continue;
                using var execution = ExecutionScope.Begin(new(opened.RunId, opened.RootTask, opened.RootLane));
                var stream = new EventStream(store, codecs, opened.SessionId);
                var call = ToolCallId.New();
                stream.Append(new ToolCallRequested(call, "fixture-call", "filesystem.read", "{\"path\":\"src/Worker.cs\"}"));
                stream.Append(new ToolCallPrepared(call, "{}"));
                stream.Append(new ToolCallAuthorized(call));
                stream.Append(new ToolCallStarted(call, EffectClass.None, null));
                stream.Append(new ToolCallFailed(call, "E17: missing file", EffectOutcome.None));
                var steering = SteeringId.New(); var turnId = TurnId.New();
                stream.Append(new TurnStarted(turnId, opened.RootLane));
                stream.Append(new TurnSteeringReceived(steering, opened.RunId, opened.RootLane, turnId, "[\"keep Spanish\"]"));
                stream.Append(new TurnSteeringApplied(steering, opened.RunId, opened.RootLane, turnId, 0));
                stream.Append(new TurnCompleted(turnId));
            }
            Assert.Equal("ok", Command(server, "conversation.resume", opened.SessionId.ToString()).Status);
            Assert.Equal("ok", Command(server, "conversation.compact").Status);
            var checkpoint = store.ReadFrom(opened.SessionId, 1).Select(codecs.Decode).OfType<ContextCheckpointRecorded>().Last();
            var text = artifacts.GetText(checkpoint.CheckpointArtifact.Hash)!;
            Assert.Contains("E17: missing file", text); Assert.Contains("keep Spanish", text);
            turn.Ask("continue", "Follow the task.", opened.SessionId, opened.RunId, opened.RootLane, "state", CancellationToken.None);
            Assert.DoesNotContain("E17: missing file", requests[^1].Instructions);
            Assert.DoesNotContain("keep Spanish", requests[^1].Instructions);
            Assert.Contains(requests[^1].Messages.SelectMany(message => message.Content).OfType<TextBlock>(), block => block.Text.Contains("E17: missing file", StringComparison.Ordinal));
            Assert.Contains(requests[^1].Messages.SelectMany(message => message.Content).OfType<TextBlock>(), block => block.Text.Contains("keep Spanish", StringComparison.Ordinal));
        });
    }

    [Fact]
    public void Visible_reasoning_is_not_rendered_into_context_or_compaction_prose()
    {
        var message = new ModelMessage(MessageRole.Assistant,
            [new ReasoningBlock("private-display-trace", ReasoningVisibility.Full, null), new TextBlock("visible-answer")]);
        var text = ExplorerTurn.RenderMessage(message);
        Assert.Contains("visible-answer", text); Assert.DoesNotContain("private-display-trace", text);
        var failure = new ModelMessage(MessageRole.Tool,
            [new ToolResultBlock(ToolCallId.New(), [new TextBlock("missing file")], true)]);
        Assert.Contains("[ERROR] missing file", ExplorerTurn.RenderMessage(failure));
    }

    private static void WithHistory(Action<OmniServer, InMemoryEventStore, EventCodecs, FileArtifactStore,
        TestRun.Opened, ExplorerTurn, List<ModelRequest>> body)
    {
        var root = Path.Combine(Path.GetTempPath(), "omni-conversations-" + Guid.NewGuid().ToString("N"));
        var store = new InMemoryEventStore(); var codecs = EventCodecs.Create(); var artifacts = new FileArtifactStore(root);
        var server = new OmniServer(store, codecs, new InMemoryAuditSink(), artifacts: artifacts, platformPathsFactory: () => new Paths(root));
        Command(server, "conversation.new"); var opened = TestRun.Open(store, server.LastSessionId()!);
        var tools = OmniHost.CreateExplorerTools(); var executor = OmniHost.CreateExplorerExecutor(tools.Catalog(), Path.GetTempPath());
        var requests = new List<ModelRequest>();
        var harness = new HarnessPolicy(ToolCallFormat.Native, ToolMode.Direct, 4, GuidanceLevel.Off, 1,
            PlanControl.RuntimeDriven, 4, new ContextManagementPolicy(100_000, 10_000, 12, 10_000, 160));
        var turn = new ExplorerTurn((request, _) =>
        {
            requests.Add(request);
            return new ModelResponse([new TextBlock(string.Join(' ', Enumerable.Repeat("answer", 60)))], StopReason.EndTurn,
                new TokenUsage(10, 60, 0, 0, 0), null, new ProviderMetadata("scripted", "test", null));
        }, executor, tools.Catalog(), new ContextMaterializer(new FakeTokenCounter(), []),
            new ExecutionFingerprint("rules", "tools", "model", "context", "none", "M3"),
            new ModelSelection(new ModelIdValue("scripted"), 600, ToolMode.Direct, null), store, codecs, artifacts,
            new InMemoryAuditSink(), new RedactionPolicy(), harness);
        try { body(server, store, codecs, artifacts, opened, turn, requests); }
        finally { if (Directory.Exists(root)) Directory.Delete(root, recursive: true); }
    }
}
