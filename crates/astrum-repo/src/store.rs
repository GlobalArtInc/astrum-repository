use std::collections::{BTreeMap, BTreeSet};

use astrum_db::entity::{blob_store, cleanup_policy, content_policy, repository, routing_rule};
use sea_orm::prelude::Uuid;
use sea_orm::sea_query::{Expr, Func};
use sea_orm::{
    ActiveValue, ColumnTrait, ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend,
    DbErr, EntityTrait, ExprTrait, QueryFilter, QueryOrder, QuerySelect, SqlErr, Statement,
    TransactionTrait,
};

use crate::RepositoryType;
use crate::config::{DomainRouting, Problem, Problems, Repository, Section, Signing, Spec};
use crate::routing::RoutingRule;

const WRITE_LOCK: i64 = i64::from_be_bytes(*b"astrrepo");

const LISTING_TOKENS: &str = "\
SELECT id, name, user_id, customer, repositories \
FROM access_token \
WHERE repositories IS NOT NULL AND $1 = ANY(repositories) \
ORDER BY id \
FOR UPDATE";
const DROPPING_TOKENS: &str = "DELETE FROM access_token WHERE id = ANY($1)";
const NARROWING_TOKENS: &str = "\
UPDATE access_token SET repositories = array_remove(repositories, $2) \
WHERE id = ANY($1)";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenChange {
    pub id: Uuid,
    pub name: String,
    pub user_id: String,
    pub customer: Option<String>,
    pub repositories: Vec<String>,
    pub removed: bool,
}

#[derive(Clone, Debug)]
pub struct Deleted {
    pub repository: Repository,
    pub tokens: Vec<TokenChange>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the database refused a query: {0}")]
    Query(#[from] DbErr),
    #[error("the stored repository \"{name}\" cannot be read: {reason}")]
    Stored { name: String, reason: String },
}

#[derive(Debug, thiserror::Error)]
pub enum WriteError {
    #[error("the configuration is not valid")]
    Invalid(Vec<Problem>),
    #[error("{0}")]
    Refused(String),
    #[error("the repository \"{0}\" does not exist")]
    NotFound(String),
    #[error(transparent)]
    Store(#[from] Error),
}

impl From<DbErr> for WriteError {
    fn from(error: DbErr) -> Self {
        WriteError::Store(Error::Query(error))
    }
}

pub async fn list(db: &impl ConnectionTrait) -> Result<Vec<Repository>, Error> {
    repository::Entity::find()
        .order_by_asc(repository::Column::Name)
        .all(db)
        .await?
        .into_iter()
        .map(read)
        .collect()
}

pub async fn find(db: &impl ConnectionTrait, name: &str) -> Result<Option<Repository>, Error> {
    repository::Entity::find()
        .filter(
            Expr::expr(Func::lower(Expr::col(repository::Column::Name))).eq(name.to_lowercase()),
        )
        .one(db)
        .await?
        .map(read)
        .transpose()
}

pub async fn docker_on_port(
    db: &impl ConnectionTrait,
    port: u16,
) -> Result<Option<Repository>, Error> {
    repository::Entity::find()
        .filter(Expr::col(repository::Column::Format).eq("docker"))
        .filter(Expr::cust_with_values(
            "(attributes #>> $1::text[] = $3 OR attributes #>> $2::text[] = $3)",
            [
                "{docker,httpPort}".to_owned(),
                "{docker,httpsPort}".to_owned(),
                port.to_string(),
            ],
        ))
        .order_by_asc(repository::Column::Name)
        .one(db)
        .await?
        .map(read)
        .transpose()
}

pub async fn docker_on_subdomain(
    db: &impl ConnectionTrait,
    subdomain: &str,
) -> Result<Option<Repository>, Error> {
    repository::Entity::find()
        .filter(Expr::col(repository::Column::Format).eq("docker"))
        .filter(Expr::cust_with_values(
            "lower(attributes #>> $1::text[]) = $2",
            ["{docker,subdomain}".to_owned(), subdomain.to_lowercase()],
        ))
        .order_by_asc(repository::Column::Name)
        .one(db)
        .await?
        .map(read)
        .transpose()
}

pub async fn keep_signing_key(
    db: &DatabaseConnection,
    name: &str,
    section: Section,
    sealed: String,
) -> Result<Option<String>, Error> {
    let txn = db.begin().await?;
    txn.execute_unprepared(&format!("SELECT pg_advisory_xact_lock({WRITE_LOCK})"))
        .await?;
    let Some(mut repository) = find(&txn, name).await? else {
        return Ok(None);
    };
    if repository.spec().presence(section).is_none() {
        return Ok(None);
    }
    let Some(slot) = repository.attributes.signing_of(section) else {
        return Ok(None);
    };
    if let Some(kept) = slot
        .as_ref()
        .and_then(|signing| signing.keypair.clone())
        .filter(|kept| !kept.is_empty())
    {
        txn.commit().await?;
        return Ok(Some(kept));
    }
    *slot = Some(Signing {
        keypair: Some(sealed.clone()),
        passphrase: None,
    });
    repository::Entity::update(repository::ActiveModel {
        name: ActiveValue::Unchanged(repository.name.clone()),
        attributes: ActiveValue::Set(repository.stored_attributes()),
        updated_at: ActiveValue::Set(chrono::Utc::now().fixed_offset()),
        ..Default::default()
    })
    .exec(&txn)
    .await?;
    txn.commit().await?;
    Ok(Some(sealed))
}

type HostOf = fn(&Repository) -> Option<&str>;

fn subdomain_of(repository: &Repository) -> Option<&str> {
    repository
        .attributes
        .docker
        .as_ref()
        .and_then(|docker| docker.subdomain.as_deref())
}

fn registry_host_of(repository: &Repository) -> Option<&str> {
    repository
        .attributes
        .terraform
        .as_ref()
        .and_then(|terraform| terraform.registry_host.as_deref())
}

fn read(row: repository::Model) -> Result<Repository, Error> {
    let name = row.name.clone();
    Repository::from_stored(
        row.name,
        &row.format,
        &row.kind,
        row.online,
        row.blob_store,
        row.attributes,
    )
    .map_err(|reason| Error::Stored { name, reason })
}

pub struct Writer {
    txn: DatabaseTransaction,
    repositories: Vec<Repository>,
    blob_stores: BTreeSet<String>,
    grouped: BTreeMap<String, String>,
    cleanup_policies: BTreeMap<String, String>,
    content_policies: BTreeSet<String>,
    routing_rules: BTreeSet<String>,
    reserved_ports: Vec<u16>,
}

impl Writer {
    pub async fn begin(db: &DatabaseConnection) -> Result<Self, Error> {
        let txn = db.begin().await?;
        txn.execute_unprepared(&format!("SELECT pg_advisory_xact_lock({WRITE_LOCK})"))
            .await?;
        let repositories = list(&txn).await?;
        let stores: Vec<(String, String, serde_json::Value)> = blob_store::Entity::find()
            .select_only()
            .column(blob_store::Column::Name)
            .column(blob_store::Column::Kind)
            .column(blob_store::Column::Attributes)
            .into_tuple()
            .all(&txn)
            .await?;
        let mut grouped = BTreeMap::new();
        for (name, kind, attributes) in &stores {
            if kind != "Group" {
                continue;
            }
            for member in attributes["group"]["members"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(serde_json::Value::as_str)
            {
                grouped.insert(member.to_owned(), name.clone());
            }
        }
        let blob_stores = stores.into_iter().map(|(name, _, _)| name).collect();
        let cleanup_policies: Vec<(String, String)> = cleanup_policy::Entity::find()
            .select_only()
            .column(cleanup_policy::Column::Name)
            .column(cleanup_policy::Column::Format)
            .into_tuple()
            .all(&txn)
            .await?;
        let content_policies: Vec<String> = content_policy::Entity::find()
            .select_only()
            .column(content_policy::Column::Name)
            .into_tuple()
            .all(&txn)
            .await?;
        let routing_rules: Vec<String> = routing_rule::Entity::find()
            .select_only()
            .column(routing_rule::Column::Name)
            .into_tuple()
            .all(&txn)
            .await?;
        Ok(Self {
            txn,
            repositories,
            blob_stores,
            grouped,
            cleanup_policies: cleanup_policies.into_iter().collect(),
            content_policies: content_policies.into_iter().collect(),
            routing_rules: routing_rules.into_iter().collect(),
            reserved_ports: Vec::new(),
        })
    }

    pub fn reserving(mut self, ports: impl IntoIterator<Item = u16>) -> Self {
        self.reserved_ports.extend(ports);
        self
    }

    pub fn find(&self, name: &str) -> Option<&Repository> {
        self.repositories
            .iter()
            .find(|repository| repository.is_named(name))
    }

    pub async fn create(self, repository: Repository) -> Result<Repository, WriteError> {
        let mut problems = Problems::default();
        if self.find(&repository.name).is_some() {
            problems.add(
                "name",
                "is already used by another repository (names ignore case)",
            );
        }
        if reserved_name(&repository.name) {
            problems.add(
                "name",
                format!(
                    "\"{}\" is reserved for the replication protocol and cannot name a repository",
                    repository.name
                ),
            );
        }
        self.check(&repository, &mut problems);
        if let Some(blob_store) = repository.blob_store()
            && let Some(group) = self.grouped.get(blob_store)
        {
            problems.add(
                "blobStoreName",
                format!(
                    "the blob store \"{blob_store}\" is a member of the group \"{group}\"; use the group"
                ),
            );
        }
        problems.finish().map_err(WriteError::Invalid)?;
        let now = chrono::Utc::now().fixed_offset();
        let row = repository::ActiveModel {
            name: ActiveValue::Set(repository.name.clone()),
            format: ActiveValue::Set(repository.format.id.to_owned()),
            kind: ActiveValue::Set(repository.kind.as_str().to_owned()),
            online: ActiveValue::Set(repository.online),
            blob_store: ActiveValue::Set(repository.blob_store().map(str::to_owned)),
            attributes: ActiveValue::Set(repository.stored_attributes()),
            created_at: ActiveValue::Set(now),
            updated_at: ActiveValue::Set(now),
        };
        repository::Entity::insert(row)
            .exec(&self.txn)
            .await
            .map_err(refusal)?;
        self.txn.commit().await?;
        Ok(repository)
    }

    pub async fn update(
        self,
        name: &str,
        repository: Repository,
    ) -> Result<Repository, WriteError> {
        let existing = self
            .find(name)
            .ok_or_else(|| WriteError::NotFound(name.to_owned()))?;
        unchanged(existing, repository.spec(), Some(&repository.name))?;
        if existing.blob_store() != repository.blob_store() {
            return Err(WriteError::Refused(
                "the blob store of a repository cannot be changed".to_owned(),
            ));
        }
        let mut problems = Problems::default();
        self.check(&repository, &mut problems);
        problems.finish().map_err(WriteError::Invalid)?;
        self.save(&repository).await?;
        self.txn.commit().await?;
        Ok(repository)
    }

    pub async fn delete(self, name: &str) -> Result<Deleted, WriteError> {
        let existing = self
            .find(name)
            .cloned()
            .ok_or_else(|| WriteError::NotFound(name.to_owned()))?;
        repository::Entity::delete_by_id(existing.name.clone())
            .exec(&self.txn)
            .await?;
        for group in &self.repositories {
            let mut changed = group.clone();
            if changed.is_named(&existing.name) {
                continue;
            }
            if let Some(members) = changed.attributes.group.as_mut()
                && members.forget(&existing.name)
            {
                self.save(&changed).await?;
            }
        }
        let tokens = self.release_tokens(&existing.name).await?;
        self.txn.commit().await?;
        Ok(Deleted {
            repository: existing,
            tokens,
        })
    }

    async fn release_tokens(&self, name: &str) -> Result<Vec<TokenChange>, DbErr> {
        let listed = name.to_ascii_lowercase();
        let rows = self
            .txn
            .query_all_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                LISTING_TOKENS,
                [listed.clone().into()],
            ))
            .await?;
        let mut changes = Vec::with_capacity(rows.len());
        for row in &rows {
            let repositories: Vec<String> = row.try_get("", "repositories")?;
            changes.push(TokenChange {
                id: row.try_get("", "id")?,
                name: row.try_get("", "name")?,
                user_id: row.try_get("", "user_id")?,
                customer: row.try_get("", "customer")?,
                removed: repositories.iter().all(|kept| *kept == listed),
                repositories,
            });
        }
        let ids = |removed: bool| -> Vec<Uuid> {
            changes
                .iter()
                .filter(|change| change.removed == removed)
                .map(|change| change.id)
                .collect()
        };
        let dropped = ids(true);
        if !dropped.is_empty() {
            self.txn
                .execute_raw(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    DROPPING_TOKENS,
                    [dropped.into()],
                ))
                .await?;
        }
        let narrowed = ids(false);
        if !narrowed.is_empty() {
            self.txn
                .execute_raw(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    NARROWING_TOKENS,
                    [narrowed.into(), listed.into()],
                ))
                .await?;
        }
        Ok(changes)
    }

    pub async fn forget_cleanup_policy(
        self,
        name: &str,
    ) -> Result<Option<Vec<String>>, WriteError> {
        let deleted = cleanup_policy::Entity::delete_by_id(name.to_owned())
            .exec(&self.txn)
            .await?;
        if deleted.rows_affected == 0 {
            return Ok(None);
        }
        let mut changed = Vec::new();
        for repository in &self.repositories {
            let Some(names) = repository
                .attributes
                .cleanup
                .as_ref()
                .and_then(|cleanup| cleanup.policy_names.as_ref())
            else {
                continue;
            };
            if !names.iter().any(|known| known == name) {
                continue;
            }
            let mut updated = repository.clone();
            let kept: Vec<String> = names
                .iter()
                .filter(|known| *known != name)
                .cloned()
                .collect();
            updated.attributes.cleanup = match kept.is_empty() {
                true => None,
                false => Some(crate::config::Cleanup {
                    policy_names: Some(kept),
                }),
            };
            self.save(&updated).await?;
            changed.push(repository.name.clone());
        }
        self.txn.commit().await?;
        Ok(Some(changed))
    }

    pub fn content_policy_users(&self, policy: &str) -> Vec<String> {
        self.repositories
            .iter()
            .filter(|repository| {
                repository
                    .attributes
                    .policy
                    .as_ref()
                    .and_then(|attached| attached.name.as_deref())
                    == Some(policy)
            })
            .map(|repository| repository.name.clone())
            .collect()
    }

    pub fn transaction(&self) -> &DatabaseTransaction {
        &self.txn
    }

    pub async fn commit(self) -> Result<(), Error> {
        self.txn.commit().await?;
        Ok(())
    }

    pub fn rule_users(&self, rule: &str) -> Vec<String> {
        self.repositories
            .iter()
            .filter(|repository| repository.attributes.routing_rule_name.as_deref() == Some(rule))
            .map(|repository| repository.name.clone())
            .collect()
    }

    fn rule_named(&self, name: &str) -> Option<&String> {
        self.routing_rules
            .iter()
            .find(|known| known.eq_ignore_ascii_case(name))
    }

    pub async fn create_rule(self, rule: RoutingRule) -> Result<RoutingRule, WriteError> {
        if self.rule_named(&rule.name).is_some() {
            return Err(rule_name_taken());
        }
        let now = chrono::Utc::now().fixed_offset();
        routing_rule::Entity::insert(routing_rule::ActiveModel {
            name: ActiveValue::Set(rule.name.clone()),
            description: ActiveValue::Set(rule.description.clone()),
            mode: ActiveValue::Set(rule.mode.as_str().to_owned()),
            matchers: ActiveValue::Set(serde_json::json!(rule.matchers)),
            created_at: ActiveValue::Set(now),
            updated_at: ActiveValue::Set(now),
        })
        .exec(&self.txn)
        .await
        .map_err(rule_refusal)?;
        self.txn.commit().await?;
        Ok(rule)
    }

    pub async fn update_rule(
        self,
        name: &str,
        rule: RoutingRule,
    ) -> Result<(RoutingRule, Vec<String>), WriteError> {
        if !self.routing_rules.contains(name) {
            return Err(WriteError::NotFound(name.to_owned()));
        }
        if rule.name != name
            && self
                .rule_named(&rule.name)
                .is_some_and(|other| other != name)
        {
            return Err(rule_name_taken());
        }
        let now = chrono::Utc::now().fixed_offset();
        routing_rule::Entity::update_many()
            .col_expr(routing_rule::Column::Name, Expr::value(rule.name.clone()))
            .col_expr(
                routing_rule::Column::Description,
                Expr::value(rule.description.clone()),
            )
            .col_expr(routing_rule::Column::Mode, Expr::value(rule.mode.as_str()))
            .col_expr(
                routing_rule::Column::Matchers,
                Expr::value(serde_json::json!(rule.matchers)),
            )
            .col_expr(routing_rule::Column::UpdatedAt, Expr::value(now))
            .filter(routing_rule::Column::Name.eq(name))
            .exec(&self.txn)
            .await
            .map_err(rule_refusal)?;
        let mut renamed = Vec::new();
        if rule.name != name {
            for user in self.rule_users(name) {
                if let Some(found) = self.find(&user) {
                    let mut changed = found.clone();
                    changed.attributes.routing_rule_name = Some(rule.name.clone());
                    self.save(&changed).await?;
                    renamed.push(user);
                }
            }
        }
        self.txn.commit().await?;
        Ok((rule, renamed))
    }

    pub async fn delete_rule(self, name: &str) -> Result<(), WriteError> {
        if !self.routing_rules.contains(name) {
            return Err(WriteError::NotFound(name.to_owned()));
        }
        let users = self.rule_users(name);
        if !users.is_empty() {
            return Err(WriteError::Refused(format!(
                "Routing rule is still in use by {} repositories.",
                users.len()
            )));
        }
        routing_rule::Entity::delete_by_id(name.to_owned())
            .exec(&self.txn)
            .await?;
        self.txn.commit().await?;
        Ok(())
    }

    async fn save(&self, repository: &Repository) -> Result<(), WriteError> {
        repository::Entity::update(repository::ActiveModel {
            name: ActiveValue::Unchanged(repository.name.clone()),
            online: ActiveValue::Set(repository.online),
            attributes: ActiveValue::Set(repository.stored_attributes()),
            updated_at: ActiveValue::Set(chrono::Utc::now().fixed_offset()),
            ..Default::default()
        })
        .exec(&self.txn)
        .await?;
        Ok(())
    }

    fn check(&self, candidate: &Repository, problems: &mut Problems) {
        if let Some(blob_store) = candidate.blob_store()
            && !self.blob_stores.contains(blob_store)
        {
            problems.add(
                "blobStoreName",
                format!("the blob store \"{blob_store}\" does not exist"),
            );
        }
        let cleanup = candidate.attributes.cleanup.as_ref();
        for policy in cleanup
            .and_then(|cleanup| cleanup.policy_names.as_ref())
            .into_iter()
            .flatten()
        {
            match self.cleanup_policies.get(policy) {
                None => problems.add(
                    "policyNames",
                    format!("the cleanup policy \"{policy}\" does not exist"),
                ),
                Some(format) if format != "*" && format != candidate.format.id => problems.add(
                    "policyNames",
                    format!(
                        "the cleanup policy \"{policy}\" is for {format} repositories, not {}",
                        candidate.format.id
                    ),
                ),
                Some(_) => {}
            }
        }
        if let Some(policy) = candidate
            .attributes
            .policy
            .as_ref()
            .and_then(|policy| policy.name.as_deref())
            && !self.content_policies.contains(policy)
        {
            problems.add(
                "policyName",
                format!("the content policy \"{policy}\" does not exist"),
            );
        }
        if let Some(rule) = &candidate.attributes.routing_rule_name
            && !self.routing_rules.contains(rule)
        {
            problems.add(
                "routingRuleName",
                format!("the routing rule \"{rule}\" does not exist"),
            );
        }
        self.check_group(candidate, problems);
        self.check_ports(candidate, problems);
        self.check_hosts(candidate, problems);
        self.check_domain(candidate, problems);
    }

    fn check_domain(&self, candidate: &Repository, problems: &mut Problems) {
        let Some((host, routing)) = candidate.domain() else {
            return;
        };
        let others = || {
            self.repositories.iter().filter(|other| {
                !other.is_named(&candidate.name)
                    && other.domain().is_some_and(|(used, _)| used == host)
            })
        };
        let exclusive = others().find(|other| {
            routing == DomainRouting::Root
                || other
                    .domain()
                    .is_some_and(|(_, other_routing)| other_routing == DomainRouting::Root)
        });
        if let Some(other) = exclusive {
            problems.add(
                "domainHost",
                format!(
                    "the domain {host} is used by the repository \"{}\"; a domain is shared only when every repository on it uses path routing",
                    other.name
                ),
            );
            return;
        }
        let path = candidate.domain_path();
        if let Some(other) = others().find(|other| other.domain_path().eq_ignore_ascii_case(path)) {
            problems.add(
                "domainPath",
                format!(
                    "{host}/{path} already leads to the repository \"{}\"",
                    other.name
                ),
            );
        }
    }

    fn check_hosts(&self, candidate: &Repository, problems: &mut Problems) {
        let checks: [(&str, &str, HostOf); 2] = [
            ("subdomain", "subdomain", subdomain_of),
            ("registryHost", "registry host", registry_host_of),
        ];
        for (field, label, value) in checks {
            let Some(wanted) = value(candidate) else {
                continue;
            };
            let taken = self.repositories.iter().find(|other| {
                !other.is_named(&candidate.name)
                    && value(other).is_some_and(|used| used.eq_ignore_ascii_case(wanted))
            });
            if let Some(other) = taken {
                problems.add(
                    field,
                    format!(
                        "the {label} {wanted} is used by the repository \"{}\"",
                        other.name
                    ),
                );
            }
        }
    }

    fn check_group(&self, candidate: &Repository, problems: &mut Problems) {
        let Some(group) = candidate.group() else {
            return;
        };
        for member in group.members() {
            if candidate.is_named(member) {
                problems.add(
                    "memberNames",
                    format!("the group \"{}\" cannot be its own member", candidate.name),
                );
                continue;
            }
            match self.find(member) {
                None => problems.add(
                    "memberNames",
                    format!("the repository \"{member}\" does not exist"),
                ),
                Some(found) if found.format != candidate.format => problems.add(
                    "memberNames",
                    format!(
                        "the repository \"{member}\" is a {} repository, not {}",
                        found.format.id, candidate.format.id
                    ),
                ),
                Some(found) if self.reaches(found, &candidate.name) => problems.add(
                    "memberNames",
                    format!(
                        "the group \"{member}\" contains \"{}\", so it cannot be its member",
                        candidate.name
                    ),
                ),
                Some(_) => {}
            }
        }
        if let Some(writable) = &group.writable_member {
            if !group.contains(writable) {
                problems.add("writableMember", "must be one of the members of the group");
            } else if self
                .find(writable)
                .is_some_and(|found| found.kind != RepositoryType::Hosted)
            {
                problems.add("writableMember", "must be a hosted repository");
            }
        }
    }

    fn reaches(&self, from: &Repository, target: &str) -> bool {
        let mut seen = BTreeSet::new();
        let mut pending = vec![from];
        while let Some(repository) = pending.pop() {
            if repository.is_named(target) {
                return true;
            }
            if !seen.insert(repository.name.to_ascii_lowercase()) {
                continue;
            }
            if let Some(group) = repository.group() {
                pending.extend(
                    group
                        .members()
                        .iter()
                        .filter_map(|member| self.find(member)),
                );
            }
        }
        false
    }

    fn check_ports(&self, candidate: &Repository, problems: &mut Problems) {
        let Some(docker) = &candidate.attributes.docker else {
            return;
        };
        for (field, port) in docker.ports() {
            if u16::try_from(port).is_ok_and(|port| self.reserved_ports.contains(&port)) {
                problems.add(
                    field,
                    format!("Port {port} is already used by the application"),
                );
                continue;
            }
            let taken = self.repositories.iter().find(|other| {
                !other.is_named(&candidate.name)
                    && other
                        .attributes
                        .docker
                        .as_ref()
                        .is_some_and(|docker| docker.ports().any(|(_, used)| used == port))
            });
            if let Some(other) = taken {
                problems.add(
                    field,
                    format!(
                        "the port {port} is used by the repository \"{}\"",
                        other.name
                    ),
                );
            }
        }
    }
}

pub const RESERVED_NAMES: [&str; 2] = ["remotes", "capabilities"];

pub fn reserved_name(name: &str) -> bool {
    RESERVED_NAMES
        .iter()
        .any(|reserved| reserved.eq_ignore_ascii_case(name))
}

pub fn unchanged(existing: &Repository, spec: Spec, name: Option<&str>) -> Result<(), WriteError> {
    if existing.spec() != spec {
        return Err(WriteError::Refused(format!(
            "the repository \"{}\" is a {} {} repository; its format and type cannot change",
            existing.name, existing.format.id, existing.kind
        )));
    }
    if name.is_some_and(|name| name != existing.name) {
        return Err(WriteError::Refused(
            "a repository cannot be renamed".to_owned(),
        ));
    }
    Ok(())
}

fn rule_name_taken() -> WriteError {
    WriteError::Invalid(vec![Problem::new(
        "name",
        "is already used by another routing rule (names ignore case)",
    )])
}

fn rule_refusal(error: DbErr) -> WriteError {
    match error.sql_err() {
        Some(SqlErr::UniqueConstraintViolation(_)) => rule_name_taken(),
        _ => error.into(),
    }
}

fn refusal(error: DbErr) -> WriteError {
    match error.sql_err() {
        Some(SqlErr::UniqueConstraintViolation(_)) => WriteError::Invalid(vec![Problem::new(
            "name",
            "is already used by another repository (names ignore case)",
        )]),
        Some(SqlErr::ForeignKeyConstraintViolation(_)) => WriteError::Invalid(vec![Problem::new(
            "blobStoreName",
            "the blob store does not exist",
        )]),
        _ => error.into(),
    }
}
