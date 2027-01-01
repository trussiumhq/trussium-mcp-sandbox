# Kubernetes operations

`deploy/kubernetes.yaml` is a single-node example for the Sandbox container. It is not a complete cluster bootstrap: create the `trussium-system` namespace, the `trussium-mcp-sandbox` Secret, and the `trussium-mcp-sandbox-tls` TLS Secret before applying it. The first Secret needs `token` and `approval-secret` keys. The TLS Secret needs `tls.crt` and `tls.key`.

The manifest pins the Sandbox image tag for reproducible deploys. The current manifest uses v0.21.3. The Trussium Operator v1.16.0 default remains v0.21.2, one patch behind; this is a maintenance update to schedule with an Operator release. The default pin is in `trussium-operator/internal/controller/mcpsandbox_resources.go`, with its API description in `trussium-operator/api/v1alpha1/trussiumruntime_types.go` and the generated CRD description in `trussium-operator/config/crd/bases/runtime.trussium.io_trussiumruntimes.yaml`. The source and generated description currently agree on v0.21.2.

When adopting a new Sandbox release, check its release assets and package validation results, update the tag, apply the manifest, and wait for the replacement pod:

```sh
kubectl apply -f deploy/kubernetes.yaml
kubectl -n trussium-system rollout status deployment/trussium-mcp-sandbox
```

## Storage and availability

The deployment has one replica and uses the `Recreate` strategy. Its approval nonce database is stored on a `ReadWriteOnce` PVC, so a rolling update could attempt to mount the claim from two pods. The workspace is an `emptyDir`; files in `/workspace` are lost when the pod is replaced. Back up or persist workspace data separately if it must survive pod replacement.

Both Kubernetes probes call `/health/live`. This endpoint reports process liveness; it does not check MCP authentication, Harness connectivity, or a separate readiness condition. The current Sandbox does not expose a distinct `/health/ready` endpoint.

## Network and metrics

The NetworkPolicy permits ingress on port 8080 from Harness-labeled pods and permits DNS plus outbound TCP 80/443 to public addresses. It excludes private address ranges and the cloud metadata address. NetworkPolicy enforcement depends on the cluster CNI. Review the permitted Harness labels and egress destinations for the cluster before applying this sample.

`/metrics` currently has no bearer-token check. The sample NetworkPolicy does not allow a monitoring scraper, so exposing metrics requires an explicit, restricted ingress rule for the monitoring workload. Keep that route restricted to trusted monitoring workloads.

## What CI establishes

The Linux release job installs the DEB, checks that the expected binaries and update files exist, then removes the package. The Windows release job installs the MSI, checks its installed files, then uninstalls it. Separate worker installer checks exercise setup and service/task lifecycle behavior. These checks do not establish a full operator enrollment and authenticated MCP health flow from each installed DEB or MSI package.

## Open validation work

| Gap | Evidence in this repository | Owner | Next action |
| --- | --- | --- | --- |
| Installed DEB/MSI enrollment and authenticated health | `.github/workflows/rust-release.yml` package steps install packages and inspect files; `.github/workflows/ci.yml` separately tests worker setup/service lifecycle. Neither runs end-to-end enrollment and authenticated MCP health from each installed package. | Sandbox release maintainers | Add post-install Linux and Windows smoke checks that configure a node, start the packaged service, and verify authenticated MCP health. |
| Kubernetes application-level connectivity | `.github/workflows/ci.yml` `container-and-k8s` builds and loads the image, applies the manifest, waits for Deployment rollout, and prints the NetworkPolicy. It does not call MCP through the Service with the test token. | Sandbox CI maintainers | After rollout, send an authenticated MCP request through the ClusterIP Service over TLS and assert the expected response. |
| Operator image alignment | Operator v1.16.0 source default is v0.21.2 in `trussium-operator/internal/controller/mcpsandbox_resources.go`; this manifest pins v0.21.3. | Operator maintainers | Align the default when preparing the next Operator release, and regenerate its CRD description in the same change. |
| Metrics access control | `rust/src/main.rs` `metrics` handler does not check request authorization; the sample NetworkPolicy does not admit monitoring scrapes. | Sandbox maintainers and cluster operator | Keep metrics unreachable from untrusted networks; if scraping is needed, add a restricted rule for the monitoring workload and track application-level auth separately. |
